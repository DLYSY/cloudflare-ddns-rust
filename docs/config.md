# 配置DNS

脚本默认会读取二进制文件同目录下的 `config.toml` 与 `config.json`作为配置，当两者同时存在时，`config.toml` 的优先级更高。

## 配置文件结构

我们先给出配置文件的结构，其具体字段将会在下文说明。

### toml 格式的配置字段如下

```toml
delay = 60              # 循环周期，单位：秒，仅在 --loops 下生效，默认 60
log_level = "trace"     # 日志级别，默认 info
multi_thread = false    # 多线程 runtime， 默认 false

[[dns_records]]
api_token = "<Your API Token>"
zone_id = "<Your Zone ID>"
dns_id = "<DNS ID>"
type = "A"              # A 或 AAAA，其他记录暂不支持
name = "example.com"    # 完整域名
ttl = 180               # ttl
proxied = false         #是否使用 CDN

# 添加更多的记录
[[dns_records]]
api_token = "<Your API Token>"
zone_id = "<Your Zone ID>"
dns_id = "<DNS ID>"
type = "AAAA"
name = "www.example.com"
ttl = 90
proxied = true
```

### 等效 json 如下

```json
{
   "delay": 60,
   "log_level": "trace",
   "multi_thread": false,
   "dns_records": [
      {
         "api_token": "<Your API Token>",
         "zone_id": "<Your Zone ID>",
         "dns_id": "<DNS ID>",
         "type": "A",
         "name": "example.com",
         "ttl": 180,
         "proxied": false
      },
      {
         "api_token": "<Your API Token>",
         "zone_id": "<Your Zone ID>",
         "dns_id": "<DNS ID>",
         "type": "AAAA",
         "name": "www.example.com",
         "ttl": 90,
         "proxied": true
      }
   ]
}
```

## 各字段含义

### multi_thread

默认使用 Tokio 单线程运行时。设为 `true` 时使用多线程运行时，线程数由 Tokio 决定。旧配置中的 `mutli_thread` 仍然有效，不要同时填写两个字段。

?> 因为整个脚本的性能瓶颈主要在网络 I/O，对于大多数用户，使用默认的单线程已经足够快了，多线程反而会导致额外的线程调度开销。如果你需要更新的记录确实很多（大几十上百个），那么可以尝试使用多线程的 runtime，这可能可以避免大量 TLS 与 json 解析造成的单线程 CPU 瓶颈。

### 运行和内存选项

| 字段 | 默认值 | 用途 |
| --- | --- | --- |
| `delay` | `60` | `--loops` 下每轮结束后等待的秒数。 |
| `log_level` | `"info"` | release 版的日志级别；无变化的轮询不会输出 INFO。若使用 `info/正则表达式` 一类的内容过滤，需用 `cargo build --release --features log-regex` 编译，否则程序会提示错误并退出。 |
| `batch_size` | `200` | 每个 Cloudflare 写请求最多更新多少条记录（1–200），按区和 API Token 分组。设为 `1` 可禁用批量接口。 |
| `max_in_flight` | `4` | 同时在途的 Cloudflare 写请求数（1–32），不是运行时线程数。内存紧张或记录很少时可以设为 `1`。 |
| `ip_response_format` | `"plain"` | 探测源响应格式：`plain` 为单个完整地址；`json` 读取 `{"ip":"..."}`；`text` 从文本中解析由空白或标点分隔的 IP，仅接受一个不同的匹配地址。 |
| `ipv4_url` / `ipv6_url` | `https://ipv4.icanhazip.com/` / `https://ipv6.icanhazip.com/` | 自定义 HTTPS IP 探测源。响应上限为 4 KiB；IPv4 和 IPv6 会校验地址族。 |

同组的 A 和 AAAA 变更可以在一个请求中提交。每个地址族保存一个目标 IP，每条记录单独标记是否已确认。全部确认后，若下一轮探测地址不变，就不再遍历记录。某个地址族探测失败不影响另一族更新。批量请求被明确拒绝时会有限度地拆分以定位坏记录；限流退避期间暂停探测和新写入。状态只存在于进程内，重启后第一次运行会重新同步。一次性 `run` 在探测或更新失败时返回非零状态。

Docker 镜像默认使用 `--stdout-only`，由容器运行时负责日志保留，不会在数据目录写日志。Linux `scratch` 镜像包含 CA 证书以验证 HTTPS。直接运行二进制时保留原来的文件日志行为，也可手动加 `--stdout-only`。

### 本地性能测试

```sh
DDNS_BENCH_RECORDS=100 DDNS_BENCH_BATCH_SIZE=200 \
  cargo test --release --locked benchmark_rounds -- --ignored --nocapture
```

用 `DDNS_BENCH_BATCH_SIZE=1` 对比单条更新模式。测试以回环 HTTP 模拟探测源和 DNS API，不访问 Cloudflare。输出无变化和地址变化两种场景的写请求数、单轮 p95，以及 Linux 测试进程的 RSS / 峰值 RSS（包含模拟服务）。

## 获取 Zone ID

![zone id](asserts/get_zone_id.png)

## 创建 API Token

!> 出于安全考虑，请不要使用全局API Key，本项目也不支持这种使用方式！

### 创建令牌：

![alt text](asserts/get_api_key_1.png)

### 选择自定义：

![alt text](asserts/get_api_key_2.png)

### 配置 Token

![alt text](asserts/get_api_key_3.png)

- 权限一栏至少需要 DNS 的读取和编辑权限。
- 区域资源一栏可以选择“所有区域”，也可以只选择你要更新的域名。
- 其他选项根据需要配置。

### 完成

![alt text](asserts/get_api_key_4.png)

这就是下面需要用到的 Token。

?> 注意保存这个 Token，今后除非重新生成否则无法再次获取。

## 获取 DNS ID

### 类 Unix 系统

执行：

```bash
curl https://api.cloudflare.com/client/v4/zones/<Your Zone ID>/dns_records \
    -H "Authorization: Bearer <Your API Token>"
```

可以获取到如下 json：

```json
{
    "result": [
        {
            "id": "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
            "name": "www.example.com",
            "type": "A",
            "content": "0.0.0.0",
            "proxiable": true,
            "proxied": true,
            "ttl": 180,
            "settings": {},
            "meta": {},
            "comment": null,
            "tags": [],
            "created_on": "2000-01-01T00:00:00.000000Z",
            "modified_on": "2000-01-01T00:00:00.000000Z"
        },
        {
            "id": "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
            "name": "txt.example.com",
            "type": "TXT",
            "content": "abcdefg",
            "proxiable": false,
            "proxied": false,
            "ttl": 180,
            "settings": {},
            "meta": {},
            "comment": null,
            "tags": [],
            "created_on": "2000-01-01T00:00:00.000000Z",
            "modified_on": "2000-01-01T00:00:00.000000Z"
        }
    ]
}
```

即可获得对应需要更新 DNS 的 `id:xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx`

### Windows

!> 请务必使用 `PowerShell`，不要使用`命令提示符(CMD)`

使用**PowerShell**执行：

```powershell
$headers = @{
    'Authorization' = 'Bearer <Your API Token>'
}

(Invoke-RestMethod -Headers $headers https://api.cloudflare.com/client/v4/zones/<Your Zone ID>/dns_records).result
```

如果您正在使用 PowerShell 6.0+，推荐使用安全字符串方法，系统会提示您输入Token：

```powershell
(Invoke-RestMethod https://api.cloudflare.com/client/v4/zones/<Your Zone ID>/dns_records -Authentication Bearer -Token (Read-Host -AsSecureString "Input API Token")).result
```

可以获取到如下结构：

```
id          : xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx
name        : www.example.com
type        : A
content     : 0.0.0.0
proxiable   : True
proxied     : True
ttl         : 180
settings    :
meta        :
comment     :
tags        : {}
created_on  : 2000-01-01T00:00:00.000000Z
modified_on : 2000-01-01T00:00:00.000000Z

id          : xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx
name        : txt.example.com
type        : TXT
content     : "abcdefg"
proxiable   : False
proxied     : False
ttl         : 180
settings    :
meta        :
comment     :
tags        : {}
created_on  : 2000-01-01T00:00:00.000000Z
modified_on : 2000-01-01T00:00:00.000000Z
```

即可获得对应需要更新 DNS 的 `id:xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx`
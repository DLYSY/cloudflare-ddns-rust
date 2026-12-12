use clap::Parser;
use flexi_logger::{
    Age, Cleanup, Criterion, Duplicate, FileSpec, Logger, LoggerHandle, Naming, WriteMode,
    colored_detailed_format, detailed_format,
};
use log::debug;
use std::sync::LazyLock;

use crate::initialize::parse_args;

pub static ARGS: LazyLock<parse_args::Commands> =
    LazyLock::new(|| parse_args::CliArgs::parse().command);

pub fn init_log(
    datadir: &std::path::Path,
    log_level: &str,
    stdout_only: bool,
) -> Result<LoggerHandle, String> {
    if stdout_only {
        return Logger::try_with_str(log_level)
            .map_err(|e| format!("log 等级格式错误: {e}"))?
            .log_to_stdout()
            .format(detailed_format)
            .start()
            .map_err(|e| format!("无法创建 logger: {e}"));
    }
    let logger = Logger::try_with_str(log_level)
        .map_err(|e| format!("log 等级格式错误，参考 https://docs.rs/flexi_logger/latest/flexi_logger/struct.LogSpecification.html \n{e}"))?
        .log_to_file(
            FileSpec::default()
                .directory(datadir.join("logs")) //定义日志文件位置
                .basename("ddns"),
        ) //定义日志文件名，不包含后缀
        .duplicate_to_stdout(Duplicate::Trace) //复制日志到控制台
        .rotate(
            Criterion::Age(Age::Day), // 按天轮转
            Naming::TimestampsCustomFormat {
                current_infix: None,
                format: "%Y-%m-%d",
            }, // 文件名包含日期并以天为单位轮换
            Cleanup::KeepCompressedFiles(15), // 保留15天日志并启用压缩
        )
        .format_for_stdout(colored_detailed_format) //控制台输出彩色带时间的日志格式
        .format_for_files(detailed_format) //文件中使用ANSI颜色会乱码，所以使用无颜色格式
        .write_mode(WriteMode::Async)
        .append() //指定日志文件为添加内容而不是覆盖重写
        .start()
        .map_err(|e| format!("无法创建logger句柄,回溯错误:\n{e}"))?;
    debug!("日志初始化成功");
    Ok(logger)
}

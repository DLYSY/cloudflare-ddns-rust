use flexi_logger::{
    Age, Cleanup, Criterion, Duplicate, FileSpec, Logger, LoggerHandle, Naming,
    colored_detailed_format, detailed_format,
};

pub fn init_log(
    datadir: &std::path::Path,
    log_level: &str,
    stdout_only: bool,
) -> Result<LoggerHandle, String> {
    // 不允许精简版静默忽略过滤条件，否则可能输出原本应被过滤的内容。
    if !cfg!(feature = "log-regex") && log_level.contains('/') {
        return Err("日志正则过滤需要使用 --features log-regex 编译".into());
    }
    let logger = Logger::try_with_str(log_level).map_err(|e| format!("日志等级格式错误: {e}"))?;
    let logger = if stdout_only {
        logger.log_to_stdout().format(detailed_format)
    } else {
        // 通常几分钟才有一条日志，直接写入，省去异步队列和常驻清理线程。
        logger
            .log_to_file(
                FileSpec::default()
                    .directory(datadir.join("logs"))
                    .basename("ddns"),
            )
            .duplicate_to_stdout(Duplicate::Trace)
            .format_for_stdout(colored_detailed_format)
            .format_for_files(detailed_format)
            .rotate(
                Criterion::Age(Age::Day),
                Naming::TimestampsCustomFormat {
                    current_infix: None,
                    format: "%Y-%m-%d",
                },
                Cleanup::KeepCompressedFiles(15),
            )
            .cleanup_in_background_thread(false)
            .append()
    };
    logger.start().map_err(|e| format!("无法初始化日志: {e}"))
}

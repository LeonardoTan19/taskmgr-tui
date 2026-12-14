use clap::Parser;

#[derive(Parser)]
#[command(version, about = "跨平台终端任务管理器")]
pub struct Cli {
    /// 界面语言
    #[arg(long,value_parser=["en-US","zh-CN","auto"])]
    pub lang: Option<String>,
    /// 日志级别
    #[arg(long,value_parser=["off","error","warn","info","debug","trace"])]
    pub log_level: Option<String>,
    /// 只允许查看，禁止结束进程、启停服务和切换启动项
    #[arg(long)]
    pub readonly: bool,
    /// 从指定的 TOML 文件加载采样周期、历史点数与只读设置
    #[arg(long, value_name = "PATH")]
    pub config: Option<std::path::PathBuf>,
}

impl crate::config::Settings {
    pub fn apply_cli(&mut self, cli: &crate::cli::Cli) {
        self.readonly |= cli.readonly;
        if let Some(lang) = &cli.lang {
            self.language.clone_from(lang)
        }
        if let Some(level) = &cli.log_level {
            self.level.clone_from(level)
        } else if let Ok(filter) = std::env::var("RUST_LOG")
            && !filter.is_empty()
            && tracing_subscriber::EnvFilter::try_new(&filter).is_ok()
        {
            self.level = filter
        }
    }
}

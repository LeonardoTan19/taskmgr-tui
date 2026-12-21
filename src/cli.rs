use clap::Parser;

#[derive(Parser)]
#[command(version, about = "跨平台终端任务管理器")]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
    /// 界面语言
    #[arg(global=true,long,value_parser=["en-US","zh-CN","auto"])]
    pub lang: Option<String>,
    /// 日志级别
    #[arg(global=true,long,value_parser=["off","error","warn","info","debug","trace"])]
    pub log_level: Option<String>,
    /// 只允许查看，禁止结束进程、启停服务和切换启动项
    #[arg(global = true, long)]
    pub readonly: bool,
    /// 从指定的 TOML 文件加载采样周期、历史点数与只读设置
    #[arg(global = true, long, value_name = "PATH")]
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

#[derive(clap::Subcommand)]
pub enum Command {
    /// 前台录制系统性能，可附加一个进程。按 Ctrl+C 停止
    Record(crate::record::headless::Options),
    /// 只读回放 JSONL v2，支持区间统计与导出
    Replay(crate::replay::Options),
}

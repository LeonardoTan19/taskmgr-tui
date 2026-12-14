use clap::Parser;

#[derive(Parser)]
#[command(version, about = "跨平台终端任务管理器")]
pub struct Cli {
    /// 只允许查看，禁止结束进程
    #[arg(long)]
    pub readonly: bool,
    /// 从指定的 TOML 文件加载采样周期、历史点数与只读设置
    #[arg(long, value_name = "PATH")]
    pub config: Option<std::path::PathBuf>,
}

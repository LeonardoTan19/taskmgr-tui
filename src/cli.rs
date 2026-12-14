use clap::Parser;

#[derive(Parser)]
#[command(version, about = "跨平台终端任务管理器")]
pub struct Cli {
    /// 只允许查看进程，禁止结束进程
    #[arg(long)]
    pub readonly: bool,
}

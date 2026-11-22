use std::{any::Any, sync::Arc};
use tokio::sync::mpsc;

use n64::CoreN64;
use common::{register_cores, cli::GlobalOpts};

register_cores!(
    CoreN64,
);

fn main() -> Result<(), anyhow::Error> {
    use clap::ValueEnum;
    use clap::Parser;

    let all_cores = Cores::value_variants().iter().map(|core| {
        get_core(*core)
    }).collect();

    let args = std::env::args().filter(|arg| !arg.is_empty()).collect::<Vec<_>>();

    println!("{:?}", args);



    let core = FindCore::parse_from(&args).core;
    let (global_opts, config) = parse_args_with::<GlobalOpts<Cores>>(core, args);

    let core = global_opts.core.map(|c| get_core(c));

    if global_opts.nogui || cfg!(not(feature = "dx")) {
        if let Some(core) = core {
            run_no_ui(core, config, global_opts)
        } else {
            Err(anyhow::anyhow!("--nogui requires a core"))
        }
    } else {
        #[cfg(feature = "dx")]
        dx::run(core, config, all_cores)
    }
}

fn run_no_ui(core: &dyn common::EmulationCore, config: Arc<dyn Any>, _opts: GlobalOpts::<Cores>) -> Result<(), anyhow::Error> {
    let mut instance = core.new_sync(config)?;
    let (_tx_control, mut rx_control) = mpsc::channel::<common::ControlMessage>(1);
    let (tx_update, _rx_update) = mpsc::channel::<common::UpdateMessage>(1);

    instance.run(&mut rx_control, tx_update, 0)
}

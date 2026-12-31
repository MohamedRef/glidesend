//! The same engine without a window, for tests:
//!   list [seconds]                 what is around
//!   receive [seconds]              takes everything offered
//!   send <address:port> <file>...  Quick Share to an address
//!   send-to <name> <file>...       to the first device of the list with that in its name
//!   qr <file>...                   prints the code's link and waits for a phone
//!   play <name> [file]             sound on an AirPlay speaker
//! GLIDELAB_NAME, GLIDELAB_DIR and GLIDELAB_CONFIG set what the window takes from the system.

use std::path::PathBuf;
use std::time::Duration;

use glidelab::engine::{Engine, Options, Stage};
use glidelab::event::Proto;
use glidelab::quickshare::What;

pub fn options() -> Options {
    let mut options = Options::default();
    if let Ok(name) = std::env::var("GLIDELAB_NAME") {
        options.name = name;
    }
    if let Some(dir) = std::env::var_os("GLIDELAB_DIR") {
        options.dir = dir.into();
    }
    if let Some(dir) = std::env::var_os("GLIDELAB_CONFIG") {
        options.config = dir.into();
    }
    options
}

pub fn run(args: &[String]) -> i32 {
    let runtime = tokio::runtime::Runtime::new().expect("a runtime");
    let result = runtime.block_on(command(args));
    runtime.shutdown_timeout(Duration::from_secs(1));
    match result {
        Ok(()) => 0,
        Err(why) => {
            eprintln!("{why}");
            1
        }
    }
}

async fn command(args: &[String]) -> Result<(), String> {
    let engine = Engine::start(options());
    let files = |from: usize| What::Files(args.iter().skip(from).map(PathBuf::from).collect());
    let seconds =
        |at: usize, or: u64| Duration::from_secs(args.get(at).and_then(|s| s.parse().ok()).unwrap_or(or));
    match &args[0][..] {
        "list" => {
            tokio::time::sleep(seconds(1, 6)).await;
            let state = engine.state();
            for (name, service) in state.services {
                println!("{name}: {service:?}");
            }
            for d in state.devices {
                println!("{}\t{}\t{}\t{}", d.proto.name(), d.name, d.model, d.address);
            }
            for s in state.speakers {
                println!("AirPlay\t{}\t{}\t{}\t{:?}", s.name, s.model, s.address, s.takes);
            }
            Ok(())
        }
        "receive" => {
            let end = tokio::time::Instant::now() + seconds(1, 3600);
            let mut changed = engine.watch();
            while tokio::time::timeout_at(end, changed.changed()).await.is_ok() {
                for offer in engine.state().offers {
                    println!("OFFER {} from {} pin {:?}", offer.proto.name(), offer.from, offer.pin);
                    engine.answer(&offer.id, true);
                }
            }
            for t in engine.state().transfers {
                println!("{:?} {} {} {:?}", t.stage, t.proto.name(), t.what, t.files);
            }
            Ok(())
        }
        "send" => {
            let address = args.get(1).and_then(|a| a.parse().ok()).ok_or("an address:port first")?;
            engine.send_to_address(address, files(2));
            outcome(&engine).await
        }
        "send-to" => {
            let name = args.get(1).ok_or("a name first")?;
            for _ in 0..40 {
                if let Some(device) = engine
                    .state()
                    .devices
                    .iter()
                    .find(|d| format!("{} {}", d.proto.name(), d.name).contains(&name[..]))
                {
                    engine.send(&device.key, files(2));
                    return outcome(&engine).await;
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            Err("no such device".into())
        }
        "qr" => {
            engine.send_by_code(files(1));
            println!("{}", engine.state().code.map(|c| c.1).unwrap_or_default());
            outcome(&engine).await
        }
        "play" => {
            let name = args.get(1).ok_or("a name first")?;
            for _ in 0..40 {
                if let Some(speaker) = engine.state().speakers.iter().find(|s| s.name.contains(&name[..])) {
                    engine.play(speaker.clone(), args.get(2).map(PathBuf::from));
                    return outcome(&engine).await;
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            Err("no such speaker".into())
        }
        other => Err(format!("unknown command {other}")),
    }
}

/// Waits for the one transfer a command started.
async fn outcome(engine: &Engine) -> Result<(), String> {
    let mut changed = engine.watch();
    loop {
        if let Some(t) = engine.state().transfers.iter().find(|t| !t.incoming || t.proto == Proto::AirPlay) {
            match &t.stage {
                Stage::Done => {
                    println!("DONE {} {} pin {:?} {:.1} MB/s", t.proto.name(), t.what, t.pin, t.speed / 1e6);
                    return Ok(());
                }
                Stage::Failed(why) => return Err(format!("FAILED {} {}: {why}", t.proto.name(), t.what)),
                _ => {}
            }
        }
        let _ = changed.changed().await;
    }
}

use hey::cli::args::{self, Cmd, Usage};
use hey::cli::{cmds, run};
use hey_core::settings::Settings;

#[tokio::main]
async fn main() {
    std::process::exit(real_main().await);
}

async fn real_main() -> i32 {
    let argv: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    // Hidden: Hey starts a copy of this program for an app update (PLAN 43).
    if argv.first().is_some_and(|a| a == hey::selfupdate::FLAG) {
        return hey::selfupdate::helper(argv.get(1).and_then(|p| p.parse().ok())).await;
    }
    let cmd = match args::parse(&argv) {
        Ok(c) => c,
        Err(Usage(m)) => {
            eprintln!("{m}");
            return run::USAGE;
        }
    };
    match cmd {
        Cmd::Help => {
            print!("{}", args::HELP);
            return run::OK;
        }
        Cmd::Version => {
            println!("hey {}", env!("CARGO_PKG_VERSION"));
            return run::OK;
        }
        Cmd::Serve { auto } => return hey::engine::serve(auto).await,
        _ => {}
    }
    let s = match Settings::load() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{e}");
            return run::ERROR;
        }
    };
    match cmd {
        Cmd::Prompt(o) => run::run(o, s).await,
        Cmd::Status => cmds::status(&s).await,
        Cmd::Stop => cmds::stop(&s).await,
        Cmd::Unload => cmds::unload(&s).await,
        Cmd::Cleanup(delete) => cmds::cleanup(&s, delete).await,
        Cmd::Models => cmds::models(&s).await,
        Cmd::ConfigList => cmds::config_list(&s),
        Cmd::ConfigGet(k) => cmds::config_get(&s, &k),
        Cmd::ConfigSet(k, v) => cmds::config_set(s, &k, &v),
        Cmd::Pull(w) => cmds::pull(&s, &w).await,
        Cmd::Chats(w) => cmds::chats(&w),
        Cmd::Image(w) => cmds::image(&s, &w).await,
        Cmd::Help | Cmd::Version | Cmd::Serve { .. } => unreachable!(),
    }
}

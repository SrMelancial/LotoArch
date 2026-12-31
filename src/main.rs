use lotoarch::{cli, gui, mcp, service, tr, trf};

fn main() {
    lotoarch::lang::load();
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut flag = |names: &[&str]| {
        let n = args.len();
        args.retain(|a| !names.contains(&a.as_str()));
        args.len() != n
    };
    let sim = flag(&["--simular"]);
    let json = flag(&["--json"]);
    if flag(&["--versao", "--version", "-V"]) {
        println!("lotoarch {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if flag(&["--ajuda", "--help", "-h"]) {
        std::process::exit(cli::explain(args.first()));
    }
    let code = match args.first().map(|s| s.as_str()) {
        Some("ajuda") => cli::explain(args.get(1)),
        Some("mcp" | "--mcp") => {
            mcp::run(sim);
            0
        }
        Some("servico") => match service::run(sim) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("{e}");
                1
            }
        },
        Some("encerrar") => match service::Client::attach(sim) {
            Some(mut c) => c.stop().map(|_| 0).unwrap_or(1),
            None => {
                eprintln!("{}", tr!("o serviço não está rodando", "the service is not running"));
                0
            }
        },
        Some("janela") | None => match {
            close_own_console();
            gui::run(sim)
        } {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("{}", trf!("não consegui abrir a janela: {e}\nuse \"lotoarch ajuda\" para a linha de comando", "could not open the window: {e}\nuse \"lotoarch ajuda\" for the command line"));
                1
            }
        },
        Some(t) => cli::run(t, &args[1..], sim, json),
    };
    std::process::exit(code);
}

/// On Windows, opening from the icon creates a console just for the program: the window does not need it.
/// When called from a terminal, the console belongs to someone else and stays.
#[cfg(windows)]
fn close_own_console() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetConsoleProcessList(list: *mut u32, count: u32) -> u32;
        fn FreeConsole() -> i32;
    }
    let mut ids = [0u32; 2];
    unsafe {
        if GetConsoleProcessList(ids.as_mut_ptr(), 2) == 1 {
            FreeConsole();
        }
    }
}
#[cfg(not(windows))]
fn close_own_console() {}

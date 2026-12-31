mod ai; mod app; mod champs; mod data; mod demo; mod engine; mod lcu; mod opgg; mod pro; mod review; mod riot; mod video; mod web;
#[cfg(test)] mod tests;

#[tokio::main]
async fn main() {
    if let Err(e) = run().await {
        eprintln!("\n{e:#}\n\nPress Enter to close.");
        let _ = std::io::stdin().read_line(&mut String::new());
        std::process::exit(1);
    }
}

async fn run() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let demo = args.iter().any(|a| a == "--demo");
    let app = app::App::new(data::home(), demo)?;
    let want = if demo { 5056 } else { 5055 };
    let sock = match tokio::net::TcpListener::bind(("127.0.0.1", want)).await { Ok(s) => s, Err(_) => tokio::net::TcpListener::bind(("127.0.0.1", 0)).await? };
    let port = sock.local_addr()?.port();
    let url = format!("http://127.0.0.1:{port}/");
    if demo { tokio::spawn(demo::live_loop(app.clone())); } else {
        tokio::spawn(lcu::watch(app.clone()));
        let a = app.clone();
        tokio::spawn(async move { if let Err(e) = riot::load_champions(&a).await { eprintln!("Couldn't refresh the champion list ({e}). Using the saved one."); } });
    }
    println!("Fivestack is running at {url}\nKeep this window open. Close it to quit.");
    if !args.iter().any(|a| a == "--no-window") { open_window(&url); }
    axum::serve(sock, web::router(app, port)).await?;
    Ok(())
}

/// Opens Edge or Chrome without tabs or an address bar when there is one, otherwise the default browser.
fn open_window(url: &str) {
    use std::process::Command;
    let app = format!("--app={url}");
    let mut found: Vec<std::path::PathBuf> = vec![];
    if cfg!(windows) {
        for v in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"] { if let Some(d) = std::env::var_os(v) { let d = std::path::PathBuf::from(d);
            found.push(d.join(r"Microsoft\Edge\Application\msedge.exe")); found.push(d.join(r"Google\Chrome\Application\chrome.exe")); } }
    } else if cfg!(target_os = "macos") {
        for a in ["Google Chrome", "Microsoft Edge"] { found.push(format!("/Applications/{a}.app/Contents/MacOS/{a}").into()); }
    }
    if found.iter().filter(|p| p.exists()).any(|p| Command::new(p).args([&app, "--window-size=1380,900"]).spawn().is_ok()) { return; }
    let r = if cfg!(windows) { Command::new("cmd").args(["/C", "start", "", url]).spawn() } else if cfg!(target_os = "macos") { Command::new("open").arg(url).spawn() } else { Command::new("xdg-open").arg(url).spawn() };
    if r.is_err() { println!("Open {url} in your browser."); }
}

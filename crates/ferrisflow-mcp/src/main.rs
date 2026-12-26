use ferrisflow_client::{Backend, HttpBackend};
use ferrisflow_local::{LocalStore, default_data_dir};
use ferrisflow_mcp::{Gateway, Scopes, Server};
use std::{path::PathBuf, process::ExitCode, rc::Rc};
use tracing_subscriber::EnvFilter;

const USAGE: &str = "ferrisflow-mcp [--data-dir DIR | --url SERVER] [--http ADDRESS] [--read-only] [--schedules]

Serves the Model Context Protocol on stdin and stdout, or over HTTP.

  --data-dir DIR  On-device store to use (default: the desktop app's).
  --url SERVER    Use a running Ferrisflow server instead. Over stdio, sign in with
                  FERRISFLOW_TOKEN, or FERRISFLOW_USERNAME and FERRISFLOW_PASSWORD.
  --http ADDRESS  Serve http://ADDRESS/mcp instead, such as 127.0.0.1:8765. With
                  --url, every caller signs in to that server with their own
                  Authorization header. On the on-device store, set
                  FERRISFLOW_MCP_TOKEN and send it as a bearer token.
  --read-only     Offer only tools that change nothing.
  --schedules     Also fire workflow schedules from this process (on-device store).";

#[derive(Default)]
struct Options {
    data_dir: Option<PathBuf>,
    url: Option<String>,
    http: Option<String>,
    read_only: bool,
    schedules: bool,
}

fn options() -> Result<Option<Options>, String> {
    let mut options = Options { url: std::env::var("FERRISFLOW_URL").ok(), ..Options::default() };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--data-dir" => options.data_dir = Some(args.next().ok_or("--data-dir needs a folder")?.into()),
            "--url" => options.url = Some(args.next().ok_or("--url needs an address")?),
            "--http" => options.http = Some(args.next().ok_or("--http needs an address, such as 127.0.0.1:8765")?),
            "--read-only" => options.read_only = true,
            "--schedules" => options.schedules = true,
            "--help" | "-h" => return Ok(None),
            other => return Err(format!("unknown option {other}")),
        }
    }
    // An explicit folder wins over a server named only by the environment.
    if options.data_dir.is_some() {
        options.url = None;
    }
    Ok(Some(options))
}

/// Scope names, read from the same variables as the server's.
fn scopes() -> Scopes {
    let defaults = Scopes::default();
    let named = |variable: &str, default: String| std::env::var(variable).unwrap_or(default);
    Scopes {
        read: named("OAUTH_READ_SCOPE", defaults.read),
        write: named("OAUTH_WRITE_SCOPE", defaults.write),
        admin: named("OAUTH_ADMIN_SCOPE", defaults.admin),
    }
}

async fn remote(url: &str) -> Result<Rc<dyn Backend>, String> {
    let backend = HttpBackend::new(url);
    if let Ok(token) = std::env::var("FERRISFLOW_TOKEN") {
        backend.set_bearer_token(&token);
    } else if let (Ok(username), Ok(password)) =
        (std::env::var("FERRISFLOW_USERNAME"), std::env::var("FERRISFLOW_PASSWORD"))
    {
        backend.sign_in(&username, &password).await.map_err(|error| error.message().to_owned())?;
    }
    Ok(Rc::new(backend))
}

fn run() -> Result<(), String> {
    let Some(options) = options()? else {
        eprintln!("{USAGE}");
        return Ok(());
    };
    // stdout carries the protocol, so logs go to stderr.
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    // Check access and bind first, so a mistake stops before any data is opened.
    let token = std::env::var("FERRISFLOW_MCP_TOKEN").ok().filter(|token| !token.is_empty());
    let listener = match &options.http {
        Some(address) => {
            match (&options.url, &token) {
                (None, None) => return Err("set FERRISFLOW_MCP_TOKEN: HTTP clients must prove who they are".into()),
                (Some(_), Some(_)) => {
                    return Err("unset FERRISFLOW_MCP_TOKEN: with --url each caller signs in as themselves".into());
                }
                _ => {}
            }
            let listener = runtime
                .block_on(tokio::net::TcpListener::bind(address))
                .map_err(|error| format!("can’t listen on {address}: {error}"))?;
            let bound = listener.local_addr().map_err(|error| error.to_string())?;
            eprintln!("ferrisflow-mcp: listening on http://{bound}/mcp");
            Some(listener)
        }
        None => None,
    };
    // Many users of one server: this process holds no credentials of its own.
    let listener = match (&options.url, listener) {
        (Some(url), Some(listener)) => {
            if url.starts_with("http://") {
                eprintln!("ferrisflow-mcp: callers’ credentials go to {url} unencrypted unless it is this machine");
            }
            let gateway = Gateway::new(url, scopes(), options.read_only);
            return runtime.block_on(gateway.serve_http(listener)).map_err(|error| error.to_string());
        }
        (_, listener) => listener,
    };
    // The store owns its own runtime, so it is opened and dropped outside this one.
    let mut store = None;
    let backend: Rc<dyn Backend> = match &options.url {
        Some(url) => runtime.block_on(remote(url))?,
        None => {
            let directory = options.data_dir.clone().or_else(default_data_dir).ok_or("no data folder; pass --data-dir")?;
            let opened = LocalStore::open_without_background(&directory).map_err(|error| error.to_string())?;
            if options.schedules {
                opened.start_background();
            }
            let backend = opened.backend();
            store = Some(opened);
            backend
        }
    };
    let server = Server::new(backend, options.read_only);
    let result = match listener {
        Some(listener) => runtime.block_on(server.serve_http(listener, token.unwrap_or_default())),
        None => runtime.block_on(server.serve(tokio::io::BufReader::new(tokio::io::stdin()), tokio::io::stdout())),
    };
    drop(store);
    result.map_err(|error| error.to_string())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("ferrisflow-mcp: {error}");
            ExitCode::FAILURE
        }
    }
}

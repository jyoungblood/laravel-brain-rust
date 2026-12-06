use clap::{Parser, Subcommand};
use std::{path::PathBuf, time::Duration};
#[derive(Parser)]
#[command(
    version,
    about = "Laravel Brain viewer and source-only Rust architecture scanner"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}
#[derive(clap::Args, Clone)]
struct Project {
    /// Enrich the scan with an explicitly exported database metadata catalogue.
    #[arg(long)]
    catalogue: Option<PathBuf>,
    /// Cargo package directory to analyze (virtual workspace roots are unsupported).
    #[arg(long, default_value = ".")]
    project: PathBuf,
    /// Snapshot file, relative to the current working directory unless absolute.
    #[arg(long, default_value = ".brain/snapshot.json")]
    store: PathBuf,
}
#[derive(Subcommand)]
enum Command {
    #[cfg(feature = "database")]
    /// Export database schema metadata without reading application rows.
    Catalogue {
        /// Environment variable containing the database connection URL.
        #[arg(long, default_value = "BRAIN_DATABASE_URL")]
        database_url_env: String,
        /// Destination for the metadata JSON file.
        #[arg(long)]
        output: PathBuf,
    },
    #[command(alias = "brain:scan")]
    /// Analyze Rust source and save an architecture snapshot.
    Scan {
        #[command(flatten)]
        options: Project,
        #[arg(long)]
        /// Poll source files and refresh the snapshot when inputs change.
        watch: bool,
        /// Ignore cached function analysis and rebuild everything.
        #[arg(long)]
        full: bool,
        #[arg(long, default_value_t = 3)]
        /// Seconds between watch checks (minimum 1).
        interval: u64,
        #[arg(long)]
        /// Also export the complete graph as JSON to this file.
        output: Option<PathBuf>,
    },
    /// Scan a package and serve its viewer on the loopback interface.
    Serve {
        #[command(flatten)]
        options: Project,
        #[arg(long, default_value_t = 5175)]
        /// Local HTTP port; use 0 to select an available port.
        port: u16,
        #[arg(long)]
        /// Refresh changed source every three seconds; reload the viewer to see it.
        watch: bool,
    },
    #[command(alias = "brain:export-context")]
    /// Export architecture context from the saved snapshot.
    ExportContext {
        #[command(flatten)]
        options: Project,
        #[arg(long)]
        /// Focus on this graph node identifier (takes precedence over --route).
        node: Option<String>,
        #[arg(long)]
        /// Focus on a route URI, name, or label.
        route: Option<String>,
        #[arg(long, default_value_t = 6000)]
        /// Approximate token budget for the Markdown context.
        budget: usize,
        #[arg(long,default_value="markdown",value_parser=["markdown","json"])]
        /// Output format.
        format: String,
        #[arg(long)]
        /// Write to a file instead of standard output.
        output: Option<PathBuf>,
    },
    #[command(alias = "brain:generate-rules")]
    /// Generate agent instruction files from the saved snapshot.
    GenerateRules {
        #[command(flatten)]
        options: Project,
        #[arg(long)]
        /// Target to generate; repeat to select several, or omit for all targets.
        target: Vec<String>,
        #[arg(long)]
        /// List selected destinations without writing files.
        dry_run: bool,
        #[arg(long)]
        /// Replace existing rule files.
        force: bool,
    },
    /// Serve MCP over standard input/output using the saved snapshot.
    Mcp {
        #[command(flatten)]
        options: Project,
    },
}
#[tokio::main]
async fn main() -> laravel_brain::Result<()> {
    match Cli::parse().command {
        #[cfg(feature = "database")]
        Command::Catalogue {
            database_url_env,
            output,
        } => {
            let url = std::env::var(database_url_env)
                .map_err(|_| "Database URL environment variable is unset")?;
            let catalogue = laravel_brain::catalogue::inspect(&url).await?;
            std::fs::write(output, serde_json::to_vec_pretty(&catalogue)?)?;
        }
        Command::Scan {
            options,
            watch,
            full,
            interval,
            output,
        } => {
            let mut previous = None;
            loop {
                let result = (|| -> laravel_brain::Result<()> {
                    let current = laravel_brain::store::input_fingerprint(
                        &options.project,
                        options.catalogue.as_deref(),
                    )?;
                    if previous.as_ref() == Some(&current) {
                        return Ok(());
                    }
                    let scan = laravel_brain::store::rescan_with_options(
                        &options.project,
                        &options.store,
                        options.catalogue.as_deref(),
                        full,
                    )?;
                    eprintln!(
                        "{} routes, {} nodes, {} edges; {} diagnostics",
                        scan.manifest["totalRoutes"],
                        scan.manifest["totalNodes"],
                        scan.manifest["totalEdges"],
                        scan.diagnostics.len()
                    );
                    if let Some(output) = &output {
                        std::fs::write(output, serde_json::to_vec_pretty(&scan.graph)?)?;
                    }
                    previous = Some(current);
                    Ok(())
                })();
                if !watch {
                    result?;
                    break;
                }
                if let Err(error) = result {
                    eprintln!("Rescan failed; prior snapshot retained; retrying: {error}");
                }
                tokio::time::sleep(Duration::from_secs(interval.max(1))).await;
            }
        }
        Command::Serve {
            options,
            port,
            watch,
        } => {
            let initial_fingerprint = laravel_brain::store::input_fingerprint(
                &options.project,
                options.catalogue.as_deref(),
            )?;
            let scan = laravel_brain::store::rescan_with_catalogue(
                &options.project,
                &options.store,
                options.catalogue.as_deref(),
            )?;
            let listener =
                tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).await?;
            let address = listener.local_addr()?;
            let mut state = laravel_brain::api::BrainState::new(
                options.project.canonicalize()?,
                options.store,
                scan,
                address.to_string(),
            );
            state.catalogue = options.catalogue;
            if watch {
                let state = state.clone();
                tokio::spawn(async move {
                    let mut previous = Some(initial_fingerprint);
                    loop {
                        tokio::time::sleep(Duration::from_secs(3)).await;
                        let current = laravel_brain::store::input_fingerprint(
                            &state.project,
                            state.catalogue.as_deref(),
                        )
                        .ok();
                        if current != previous {
                            match state.refresh().await {
                                Ok(_) => {
                                    previous = current;
                                    eprintln!(
                                        "Source changed; scan refreshed. Reload viewer to see changes."
                                    );
                                }
                                other => {
                                    eprintln!("Rescan failed; prior snapshot retained: {other:?}")
                                }
                            }
                        }
                    }
                });
            }
            eprintln!("Laravel Brain: http://{address}/_laravel-brain/");
            axum::serve(listener, laravel_brain::api::router(state))
                .with_graceful_shutdown(async {
                    let _ = tokio::signal::ctrl_c().await;
                })
                .await?;
        }
        Command::ExportContext {
            options,
            node,
            route,
            budget,
            format,
            output,
        } => {
            let scan = laravel_brain::store::load_for_project(&options.store, &options.project)?;
            let value = laravel_brain::intelligence::context(
                &scan,
                &options.project,
                node.as_deref(),
                route.as_deref(),
                budget,
            )?;
            let text = if format == "json" {
                serde_json::to_string_pretty(&value)?
            } else {
                value["markdown"].as_str().unwrap().into()
            };
            if let Some(path) = output {
                std::fs::write(path, text)?;
            } else {
                println!("{text}");
            }
        }
        Command::GenerateRules {
            options,
            target,
            dry_run,
            force,
        } => {
            let scan = laravel_brain::store::load_for_project(&options.store, &options.project)?;
            let (status, value) = laravel_brain::intelligence::generate_rules(
                &scan,
                &options.project,
                &target,
                force,
                dry_run,
            )?;
            println!("{}", serde_json::to_string_pretty(&value)?);
            if status != 200 {
                return Err("Existing rules were preserved. Use --force to replace them.".into());
            }
        }
        Command::Mcp { options } => laravel_brain::mcp::serve_with_catalogue(
            &options.project,
            &options.store,
            options.catalogue.as_deref(),
        )?,
    }
    Ok(())
}

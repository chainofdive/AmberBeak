//! Offline profile management. This executable has no GPUI dependency.
mod aws;
mod commands;
mod doctor;
mod mcp;
mod project;
mod reads;

use clap::{Args, Parser, Subcommand, ValueEnum};
use dbui_app::{
    domain::Environment,
    profiles::{Options, Result},
};
use serde_json::{json, Value};
use std::{path::PathBuf, process::ExitCode};

#[derive(Parser)]
#[command(
    name = "amberbeak",
    bin_name = "amberbeak",
    version,
    about = "Set up AmberBeak connections. Imports preview by default. No SQL console."
)]
struct Cli {
    /// Machine-readable output. Contains connection metadata, never passwords.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Find local settings files by name without reading their contents.
    Sources {
        #[command(subcommand)]
        source: Sources,
    },
    /// Preview a migration. Use --apply after reviewing the exact targets.
    Import {
        #[arg(value_enum)]
        source: Format,
        /// Project directory or settings file. URL import reads stdin by default.
        #[arg(long)]
        from: Option<PathBuf>,
        #[command(flatten)]
        plan: Apply,
    },
    /// Preview .amberbeak.yaml in the current directory.
    #[command(alias = "restore")]
    Init {
        #[arg(long, default_value = ".amberbeak.yaml", alias = "from")]
        file: PathBuf,
        #[command(flatten)]
        plan: Apply,
    },
    /// Write a private, password-free YAML backup. Never overwrites a file.
    #[command(alias = "backup")]
    Export {
        #[arg(long, short)]
        output: PathBuf,
        #[arg(long)]
        only: Vec<String>,
    },
    /// List saved connection metadata.
    Connections {
        #[command(subcommand)]
        action: Option<Connections>,
    },
    /// Check settings offline. Only --connect attempts an authenticated ping.
    Doctor {
        name: String,
        #[arg(long)]
        connect: bool,
        /// Never read passwords from the system credential store.
        #[arg(long, requires = "connect")]
        no_keychain: bool,
    },
    /// List AWS endpoints with the installed CLI v2. Does not import anything.
    Aws {
        #[command(subcommand)]
        action: Aws,
    },
    /// Start the desktop with a saved connection. Quit any running copy first.
    Open {
        name: String,
        #[arg(long)]
        table: Option<String>,
        #[arg(long, requires = "table")]
        schema: Option<String>,
    },
    /// Local stdio MCP. Metadata only unless a connection and columns are explicitly shared.
    Mcp {
        /// Optional, fixed DataGrip source. No file paths can be passed by tools.
        #[arg(long)]
        datagrip: Option<PathBuf>,
        #[arg(long)]
        iam_profile: Option<String>,
        /// Saved non-production connection marked read-only.
        #[arg(long, requires = "read_table")]
        read_connection: Option<String>,
        /// Grant specific columns. Repeat once per table.
        #[arg(
            long = "read-table",
            requires = "read_connection",
            value_name = "SCHEMA.TABLE:COL,COL"
        )]
        read_table: Vec<String>,
    },
}
#[derive(Subcommand)]
enum Sources {
    Datagrip {
        /// Limit discovery to this directory and its immediate projects.
        #[arg(long)]
        root: Option<PathBuf>,
    },
}
#[derive(Subcommand)]
enum Connections {
    /// List metadata. This is also the default for bare connections.
    List,
    /// Preview changes to one saved profile. No credentials or network access.
    Edit(Edit),
}

#[derive(Args)]
struct Edit {
    /// Exact name of the saved connection to correct.
    name: String,
    #[arg(long, value_enum)]
    environment: Option<Env>,
    #[arg(long, conflicts_with = "writable")]
    read_only: bool,
    /// Allow writes on this connection. Production confirmations stay active.
    #[arg(long)]
    writable: bool,
    #[arg(long, conflicts_with = "apply")]
    dry_run: bool,
    /// Save the reviewed changes. Requires the latest --expect fingerprint.
    #[arg(long)]
    apply: bool,
    #[arg(long, requires = "apply")]
    expect: Option<String>,
    #[arg(long)]
    redact: bool,
}
#[derive(Subcommand)]
enum Aws {
    Discover {
        #[arg(long)]
        profile: String,
        /// AWS region. Defaults to the region configured for the profile.
        #[arg(long)]
        region: Option<String>,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Datagrip,
    Tableplus,
    Dbeaver,
    #[value(alias = "sequelace")]
    SequelAce,
    Url,
}

#[derive(Clone, Copy, ValueEnum)]
enum Env {
    Local,
    #[value(alias = "dev")]
    Development,
    #[value(alias = "test")]
    Testing,
    Staging,
    Production,
}

impl From<Env> for Environment {
    fn from(value: Env) -> Self {
        match value {
            Env::Local => Self::Local,
            Env::Development => Self::Development,
            Env::Testing => Self::Testing,
            Env::Staging => Self::Staging,
            Env::Production => Self::Production,
        }
    }
}

#[derive(Args)]
struct Apply {
    /// Omit address, port, database, user, group and profile fields. Keeps display names.
    #[arg(long)]
    redact: bool,
    /// Preview only. This is the default.
    #[arg(long, conflicts_with = "apply")]
    dry_run: bool,
    /// Append only, without modifying existing entries or keychain items.
    #[arg(long)]
    apply: bool,
    /// Require a matching preview fingerprint.
    #[arg(long, requires = "apply")]
    expect: Option<String>,
    /// Exact connection name. Repeat to select more than one.
    #[arg(long)]
    only: Vec<String>,
    /// Select one hidden or ambiguous label by the source_id in the preview.
    #[arg(long, conflicts_with = "only")]
    source_id: Option<String>,
    /// Give a single selected connection a local display name.
    #[arg(long)]
    name: Option<String>,
    /// Select only Aurora MySQL cluster endpoints and require AWS IAM.
    #[arg(long)]
    aurora_mysql: bool,
    /// Select only standalone Redis entries, without RDS IAM overrides.
    #[arg(long, conflicts_with_all = ["aurora_mysql", "iam_profile", "region"])]
    redis: bool,
    /// Use this AWS CLI profile with RDS IAM, including SSO profiles.
    #[arg(long, alias = "profile")]
    iam_profile: Option<String>,
    /// Override the region inferred from the RDS endpoint.
    #[arg(long)]
    region: Option<String>,
    /// Override the database login name, independent of your AWS identity.
    #[arg(long)]
    user: Option<String>,
    /// Local PEM CA bundle for TLS identity verification.
    #[arg(long)]
    ca: Option<PathBuf>,
    #[arg(long)]
    group: Option<String>,
    #[arg(long, value_enum)]
    environment: Option<Env>,
    #[arg(long, conflicts_with_all = ["writable", "writable_for"])]
    read_only: bool,
    /// Allow writes on exactly one --only or --source-id selection.
    #[arg(long, conflicts_with = "writable_for")]
    writable: bool,
    /// Allow writes only for these exact source names in a batch. Repeatable.
    #[arg(long)]
    writable_for: Vec<String>,
}

impl Apply {
    fn options(&self) -> Result<Options> {
        let ca_file = self.ca.as_deref().map(doctor::ca_path).transpose()?;
        Ok(Options {
            name: self.name.clone(),
            iam_profile: self.iam_profile.clone(),
            region: self.region.clone(),
            username: self.user.clone(),
            ca_file,
            group: self.group.clone(),
            read_only: self.read_only,
            environment: self.environment.map(Into::into),
            writable: Default::default(),
        })
    }
}

fn run(action: Action) -> Result<Value> {
    use dbui_app::profiles::Catalog;
    match action {
        Action::Sources {
            source: Sources::Datagrip { root },
        } => {
            if root.as_ref().is_some_and(|p| !p.is_dir() || p.is_symlink()) {
                return Err("Choose a project or parent directory for --root.");
            }
            let files = dbui_app::profiles::datagrip_sources(root.as_deref());
            let sources = files
                .into_iter()
                .map(|path| {
                    let local = path.with_file_name("dataSources.local.xml");
                    json!({"path":path,"has_local": !local.is_symlink() && local.is_file()})
                })
                .collect::<Vec<_>>();
            Ok(json!({"sources":sources}))
        }
        Action::Import { source, from, plan } => {
            commands::migrate(commands::read(source, from.as_deref())?, plan)
        }
        Action::Init { file, plan } => commands::migrate(project::load(&file)?, plan),
        Action::Export { output, only } => project::export(&output, &only),
        Action::Connections {
            action: None | Some(Connections::List),
        } => Ok(commands::list(&Catalog::load()?)),
        Action::Connections {
            action: Some(Connections::Edit(change)),
        } => commands::edit(change),
        Action::Doctor {
            name,
            connect,
            no_keychain,
        } => {
            let mode = if !connect {
                doctor::Mode::Offline
            } else if no_keychain {
                doctor::Mode::NoKeychain
            } else {
                doctor::Mode::Connect
            };
            doctor::report(Catalog::load()?.find(&name)?, mode)
        }
        Action::Aws {
            action: Aws::Discover { profile, region },
        } => aws::discover(&profile, region.as_deref()),
        Action::Open {
            name,
            table,
            schema,
        } => commands::open(&name, table.as_deref(), schema.as_deref()),
        Action::Mcp { .. } => unreachable!(),
    }
}

fn main() -> ExitCode {
    dbui_app::init_tls();
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) if !error.use_stderr() => error.exit(),
        Err(_) => {
            // Clap's detailed errors can echo unknown input, including a pasted URL.
            if std::env::args_os().any(|s| s == "--json") {
                println!(
                    "{}",
                    json!({"error":"Invalid arguments. See amberbeak --help."})
                );
            } else {
                eprintln!("Invalid arguments. See amberbeak --help or amberbeak <command> --help. Pipe connection URLs via stdin.");
            }
            return ExitCode::from(2);
        }
    };
    if let Action::Mcp {
        datagrip,
        iam_profile,
        read_connection,
        read_table,
    } = cli.command
    {
        return mcp::serve(datagrip, iam_profile, read_connection, read_table);
    }
    let (result, exit) = match run(cli.command) {
        Ok(val) => {
            let failed = val["ok"] == false;
            (
                val,
                if failed {
                    ExitCode::FAILURE
                } else {
                    ExitCode::SUCCESS
                },
            )
        }
        Err(s) => (json!({"error":s}), ExitCode::FAILURE),
    };
    if cli.json {
        println!("{result}");
    } else if let Some(s) = result["error"].as_str() {
        eprintln!("{s}");
    } else {
        commands::print_report(&result);
    }
    exit
}

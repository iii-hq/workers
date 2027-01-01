use agent_contract::{Finding, first, run};
use anyhow::{Context, Result, bail};
use serde_json::json;
use std::{env, fs, process::ExitCode};

#[tokio::main]
async fn main() -> ExitCode {
    match cli().await {
        Ok(failed) => ExitCode::from(u8::from(failed)),
        Err(e) => {
            eprintln!("agent-contract: {e:#}");
            ExitCode::from(2)
        }
    }
}

async fn cli() -> Result<bool> {
    let mut args = env::args().skip(1);
    let (mut worker, mut id, mut script, mut output) = (None, None, None, None);
    while let Some(key) = args.next() {
        let dest = match key.as_str() {
            "--worker" => &mut worker,
            "--id" => &mut id,
            "--script" => &mut script,
            "--json" => &mut output,
            _ => {
                bail!("usage: agent-contract --worker COMMAND --id ID --script FILE [--json FILE]")
            }
        };
        *dest = Some(
            args.next()
                .with_context(|| format!("missing value for {key}"))?,
        );
    }
    let script = fs::read(script.context("missing --script")?).context("cannot read the script")?;
    let findings = run(
        &worker.context("missing --worker")?,
        &id.context("missing --id")?,
        serde_json::from_slice(&script)?,
    )
    .await?;
    let advice = first(&findings);
    for finding in &findings {
        let outcome = serde_json::to_value(finding.outcome)?;
        println!(
            "{:<4}  {}  {}",
            outcome.as_str().unwrap(),
            finding.case,
            finding.message
        );
    }
    println!("{advice}");
    if let Some(file) = output {
        fs::write(
            file,
            serde_json::to_vec_pretty(&json!({"cases":findings,"first":advice}))?,
        )?;
    }
    Ok(findings.iter().any(Finding::blocking))
}

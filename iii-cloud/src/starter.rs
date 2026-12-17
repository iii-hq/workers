//! The person's first-project starter: write a small public app in an isolated
//! folder, prove its route locally, then upload it for the cloud's review. It
//! never creates a deployment.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::process::Command;

use crate::cloud::{Req, cloud_error};
use crate::ctx::{Credential, Ctx};
use crate::error::{CloudError, Res, cut};
use crate::types::{Method, StarterPrepareRequest, StarterPrepared};

const MANIFEST: &str = r#"containers:
  api:
    worker: path://./workers/api
    scripts:
      run: node index.mjs
cloud:
  runtimes:
    api: node@24
  web:
    container: api
  groups:
    app:
      size: 0.25x
  healthcheck:
    path: /hello
    timeout: 20s
"#;

const ROOT_PACKAGE: &str = r#"{"name":"hello-api","version":"1.0.0","private":true,"workspaces":["workers/api"],"engines":{"node":">=24"}}"#;
const WORKER_PACKAGE: &str = r#"{"name":"hello-api-server","version":"1.0.0","private":true,"type":"module","engines":{"node":">=24"}}"#;
const WORKER_MANIFEST: &str = r#"iii: v1
name: hello-api
language: node
deploy: bundle
manifest: package.json
description: A minimal public HTTP API for the first iii Cloud deployment.
runtime:
  kind: javascript
scripts:
  start: node index.mjs
"#;

fn source(message: &str) -> String {
    format!(
        r#"import {{ createServer }} from 'node:http'

const message = {}
const port = Number(process.env.PORT)

if (!Number.isInteger(port) || port < 1 || port > 65535) throw new Error('PORT must be set')

createServer((request, response) => {{
  if (request.method === 'GET' && request.url === '/hello') {{
    response.writeHead(200, {{ 'content-type': 'application/json' }})
    response.end(JSON.stringify({{ message }}))
    return
  }}
  response.writeHead(404).end()
}}).listen(port, '0.0.0.0')
"#,
        serde_json::to_string(message).expect("a string serializes")
    )
}

fn valid_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok()
}

fn message(request: &StarterPrepareRequest) -> Res<String> {
    let message = request.message.trim();
    if message.is_empty()
        || message.chars().count() > 80
        || message
            .chars()
            .any(|character| character.is_control() || crate::connect::is_format(character))
    {
        return Err(CloudError::invalid(
            "message must be 1 to 80 visible characters",
        ));
    }
    Ok(message.to_string())
}

async fn call(ctx: &Ctx, credential: &Credential, request: Req) -> Res<Value> {
    let (status, body) = ctx.send(credential, &request).await?;
    if status == 401
        && request.path == "/me"
        && credential.method == Method::Browser
        && ctx.credential().await?.token == credential.token
    {
        return Err(ctx.expire(credential.method).await);
    }
    if (200..300).contains(&status) {
        Ok(body)
    } else {
        Err(cloud_error(status, &body))
    }
}

async fn target(ctx: &Ctx, credential: &Credential, request: &StarterPrepareRequest) -> Res<()> {
    let config = ctx.config().await;
    let connection = ctx.connection(&config);
    if connection.user.as_ref().map(|user| user.id.as_str()) != Some(&request.user_id) {
        return Err(CloudError::new(
            "STARTER_USER_CHANGED",
            "The signed-in iii Cloud user changed. Return to the project and try again.",
        ));
    }
    if !connection
        .teams
        .iter()
        .any(|team| team.id == request.team_id)
    {
        return Err(CloudError::new(
            "STARTER_TEAM_CHANGED",
            "The selected iii Cloud team changed. Return to the project and try again.",
        ));
    }
    if ![
        &request.user_id,
        &request.team_id,
        &request.project_id,
        &request.environment_id,
    ]
    .into_iter()
    .all(|id| valid_id(id))
    {
        return Err(CloudError::invalid(
            "user_id, team_id, project_id and environment_id must be UUIDs",
        ));
    }
    let identity = call(ctx, credential, Req::get("/me")).await?;
    if identity.pointer("/user/id").and_then(Value::as_str) != Some(&request.user_id) {
        return Err(CloudError::new(
            "STARTER_USER_CHANGED",
            "The signed-in iii Cloud user changed. Return to the project and try again.",
        ));
    }
    let project_path = format!("/teams/{}/projects/{}", request.team_id, request.project_id);
    let project = call(ctx, credential, Req::get(project_path)).await?;
    if !project.get("repository").is_some_and(Value::is_null) {
        return Err(CloudError::new(
            "STARTER_REQUIRES_EMPTY_PROJECT",
            "Start with hello-api is only for a new project without a repository.",
        ));
    }
    let environment_path = format!(
        "/teams/{}/environments/{}",
        request.team_id, request.environment_id
    );
    let environment = call(ctx, credential, Req::get(environment_path)).await?;
    if environment.get("project_id").and_then(Value::as_str) != Some(&request.project_id) {
        return Err(CloudError::new(
            "STARTER_TARGET_CHANGED",
            "That environment does not belong to this project.",
        ));
    }
    if environment.get("production").and_then(Value::as_bool) != Some(false)
        || !environment.get("branch").is_some_and(Value::is_null)
        || environment.get("status").and_then(Value::as_str) != Some("active")
    {
        return Err(CloudError::new(
            "STARTER_REQUIRES_STAGING",
            "Choose an active non-production environment without a repository.",
        ));
    }
    Ok(())
}

fn files(message: &str) -> [(&'static str, String); 5] {
    [
        ("worker-compose.yaml", MANIFEST.to_string()),
        ("package.json", ROOT_PACKAGE.to_string()),
        ("workers/api/iii.worker.yaml", WORKER_MANIFEST.to_string()),
        ("workers/api/package.json", WORKER_PACKAGE.to_string()),
        ("workers/api/index.mjs", source(message)),
    ]
}

fn materialize(root: &Path, message: &str) -> Res<()> {
    let parent = root
        .parent()
        .ok_or_else(|| CloudError::new("STARTER_FILES_FAILED", "No starter folder."))?;
    std::fs::create_dir_all(parent).map_err(io_error)?;
    std::fs::create_dir(root).map_err(io_error)?;
    for (relative, contents) in files(message) {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(io_error)?;
        }
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(io_error)?;
        use std::io::Write;
        file.write_all(contents.as_bytes()).map_err(io_error)?;
    }
    Ok(())
}

fn io_error(error: std::io::Error) -> CloudError {
    CloudError::new(
        "STARTER_FILES_FAILED",
        format!(
            "Could not prepare hello-api: {}",
            cut(&error.to_string(), 160)
        ),
    )
}

async fn verify(ctx: &Ctx, root: &Path, message: &str) -> Res<()> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).map_err(io_error)?;
    let port = listener.local_addr().map_err(io_error)?.port();
    drop(listener);
    let mut child = Command::new("node")
        .arg("workers/api/index.mjs")
        .current_dir(root)
        .env("PORT", port.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| {
            CloudError::new(
                "NODE_MISSING",
                format!(
                    "Node.js is required to verify hello-api: {}",
                    cut(&error.to_string(), 120)
                ),
            )
        })?;
    let url = format!("http://127.0.0.1:{port}/hello");
    let until = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = child.try_wait().map_err(io_error)? {
            return Err(CloudError::new(
                "STARTER_VERIFY_FAILED",
                format!("hello-api stopped before it answered ({status})."),
            ));
        }
        if let Ok(answer) = ctx.http.get(&url).send().await
            && answer.status().as_u16() == 200
        {
            let body: Value = answer.json().await.map_err(|_| {
                CloudError::new("STARTER_VERIFY_FAILED", "GET /hello did not return JSON.")
            })?;
            if body.get("message").and_then(Value::as_str) == Some(message) {
                child.kill().await.ok();
                return Ok(());
            }
            return Err(CloudError::new(
                "STARTER_VERIFY_FAILED",
                "GET /hello returned a different message.",
            ));
        }
        if tokio::time::Instant::now() >= until {
            return Err(CloudError::new(
                "STARTER_VERIFY_FAILED",
                "hello-api did not answer GET /hello within 10 seconds.",
            ));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn archive(root: &Path) -> Res<PathBuf> {
    let parent = root
        .parent()
        .ok_or_else(|| CloudError::new("STARTER_FILES_FAILED", "No starter folder."))?;
    let archive = parent.join("hello-api.tar.gz");
    let output = Command::new("tar")
        .arg("-czf")
        .arg(&archive)
        .arg("-C")
        .arg(parent)
        .args([
            "hello-api/worker-compose.yaml",
            "hello-api/package.json",
            "hello-api/workers/api/iii.worker.yaml",
            "hello-api/workers/api/package.json",
            "hello-api/workers/api/index.mjs",
        ])
        .output()
        .await
        .map_err(|error| {
            CloudError::new(
                "TAR_MISSING",
                format!("tar is required to upload hello-api: {error}"),
            )
        })?;
    if !output.status.success() {
        return Err(CloudError::new(
            "STARTER_ARCHIVE_FAILED",
            format!(
                "Could not package hello-api: {}",
                cut(&String::from_utf8_lossy(&output.stderr), 160)
            ),
        ));
    }
    Ok(archive)
}

async fn upload(
    ctx: &Ctx,
    credential: &Credential,
    request: &StarterPrepareRequest,
    archive: &Path,
) -> Res<String> {
    let bytes = tokio::fs::read(archive).await.map_err(io_error)?;
    let digest = hex::encode(Sha256::digest(&bytes));
    let config = ctx.config().await;
    let url = format!(
        "{}/teams/{}/environments/{}/uploads",
        config.api_base(),
        request.team_id,
        request.environment_id
    );
    let response = ctx
        .http
        .post(url)
        .bearer_auth(&credential.token)
        .header("Content-Type", "application/gzip")
        .header(
            "Idempotency-Key",
            format!("iii-cloud:starter:{}:{digest}", request.environment_id),
        )
        .body(bytes)
        .send()
        .await
        .map_err(|error| {
            CloudError::new(
                "CLOUD_UNREACHABLE",
                format!(
                    "iii cloud is unreachable: {}",
                    cut(&error.without_url().to_string(), 160)
                ),
            )
        })?;
    let status = response.status().as_u16();
    if status == 429 {
        return Err(CloudError::new(
            "STARTER_UPLOAD_LIMITED",
            "Cloud is limiting uploads. Wait a few seconds and run the check again.",
        )
        .with_status(status));
    }
    let body: Value = response.json().await.unwrap_or(Value::Null);
    if !(200..300).contains(&status) {
        return Err(cloud_error(status, &body));
    }
    body.get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .ok_or_else(|| CloudError::new("CLOUD_ERROR", "iii cloud sent an upload without its id."))
}

/// Prepare, prove and upload the example. The upload is inert until the person reviews and deploys it.
pub async fn prepare(ctx: &Arc<Ctx>, request: StarterPrepareRequest) -> Res<StarterPrepared> {
    let message = message(&request)?;
    let credential = ctx.credential().await?;
    target(ctx, &credential, &request).await?;
    let root = ctx
        .config()
        .await
        .data_path()
        .join("starters")
        .join(&request.environment_id)
        .join(uuid::Uuid::new_v4().to_string())
        .join("hello-api");
    materialize(&root, &message)?;
    verify(ctx, &root, &message).await?;
    let archive = archive(&root).await?;
    target(ctx, &credential, &request).await?;
    let upload_id = upload(ctx, &credential, &request, &archive).await?;
    Ok(StarterPrepared {
        upload_id,
        path: root.to_string_lossy().into_owned(),
        route: "/hello".into(),
        status: 200,
        message,
    })
}

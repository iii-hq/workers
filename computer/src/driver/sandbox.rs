//! The iii-sandbox driver: a desktop running inside an iii-sandbox microVM,
//! driven entirely through iii primitives. No executor, no socket into the
//! guest.
//!
//! iii-sandbox boots a libkrun microVM from an OCI image and exposes it only
//! through `sandbox::exec` / `sandbox::fs` over the engine bus; there is no
//! inbound TCP into the guest. So this driver does not connect to anything.
//! It boots a sandbox, brings up a virtual display (Xvfb) of the configured
//! size (which `xrandr` changes, when the image has it), and maps every desktop
//! semantic onto a `sandbox::exec` call:
//!
//! - screenshot: `import` grabs the X root and pipes JPEG to stdout, base64'd.
//! - pointer/keyboard: `xdotool` against `DISPLAY=:0`.
//!
//! A virtual display means 1:1 coordinates and no HiDPI or
//! multi-monitor ambiguity: the pixel the model reads is the pixel it clicks.
//! Pointer and shortcut calls run as a raw argv (no shell), so coordinates are
//! literal arguments and never shell-interpreted.
//!
//! Typed text never goes in a call: anybody may observe `sandbox::exec`, and
//! its trace keeps the arguments (`stdin` too). It reaches the guest as a
//! stream, in a file of a private folder that is removed before the first
//! character is typed (see [`TYPE_SCRIPT`]).

use async_trait::async_trait;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use std::sync::Arc;

use iii_sdk::{CallRequest, IIIClient, InputStream};

use super::{Driver, Screen, Shot};
use crate::typed::Press;

/// iii-sandbox is engine-owned: its functions exist only in `default`,
/// whatever namespace this worker runs in (a Compose project's, say).
const SANDBOX_NAMESPACE: &str = "default";

/// Longest a `sandbox::create` (incl. a cold OCI pull) may take before we give
/// up. The daemon recommends 300s for a cold pull.
const BOOT_TIMEOUT_MS: u64 = 300_000;
/// The virtual display the desktop renders to.
const DISPLAY: &str = ":0";
/// Most wheel notches one scroll call will send.
pub(crate) const MAX_WHEEL_NOTCHES: i64 = 50;
/// The longest side a desktop is given: the size its display starts with.
pub(crate) const MAX_SIDE: u32 = 2048;

/// Types what the file `$1/text` holds, `$2` saying how: `type` for a text,
/// `key` for a character with Shift or Alt. The folder is gone once the file is
/// open, before anything is typed: neither a failure nor a kill at the
/// deadline leaves it behind. Without a UTF-8 locale xdotool stops at the
/// first accent. `xdotool key` repeats a key it does not know, so
/// its words are dropped.
const TYPE_SCRIPT: &str = "export LC_ALL=C.UTF-8; exec 3<\"$1/text\" || exit 1; rm -rf \"$1\"; \
     if [ \"$2\" = key ]; then \
         IFS= read -r combo <&3; exec xdotool key --clearmodifiers \"$combo\" 2>/dev/null; \
     fi; \
     exec xdotool type --clearmodifiers --file - <&3";
/// The longest a new size may take.
const RESIZE_MS: u64 = 5_000;
/// Where [`TYPE_SCRIPT`]'s folders are made.
const TYPE_DIR: &str = "/tmp/.iii-computer.";

/// `set_mode` in the guest shell: give the display `screen` pixels through
/// RandR. A mode that already exists is reused. Only integers are
/// interpolated.
fn set_mode(screen: Screen) -> String {
    let Screen {
        width: w,
        height: h,
    } = screen;
    let name = format!("iii-{w}x{h}");
    format!(
        "set_mode() {{ \
            xrandr --newmode {name} 60 {w} {w} {w} {w} {h} {h} {h} {h} >/dev/null 2>&1; \
            xrandr --addmode screen {name} >/dev/null 2>&1; \
            xrandr --output screen --mode {name}; \
         }}; "
    )
}

/// Bring the display up at `screen`, printing `resizable` or `fixed` last. A
/// resizable display starts large with `-noreset` (or RandR forgets the modes
/// with its last client) and is set to `screen` before anything draws; without
/// `xrandr`, or when the mode cannot be set, it is a fixed display of that
/// size.
fn display_script(screen: Screen) -> String {
    let Screen {
        width: w,
        height: h,
    } = screen;
    let (max_w, max_h) = (w.max(MAX_SIDE), h.max(MAX_SIDE));
    format!(
        "{set_mode}\
         start_x() {{ \
            setsid Xvfb {DISPLAY} -noreset -screen 0 \"$1\"x24 -nolisten tcp >/tmp/xvfb.log 2>&1 & \
            xpid=$!; n=0; \
            while ! xdpyinfo >/dev/null 2>&1; do \
                n=$((n+1)); \
                if [ $n -gt 100 ]; then echo xvfb-timeout >&2; tail -n 20 /tmp/xvfb.log >&2; exit 1; fi; \
                sleep 0.1; \
            done; \
         }}; \
         started=; size=fixed; \
         if ! xdpyinfo >/dev/null 2>&1; then \
            if command -v xrandr >/dev/null 2>&1; then started=large; start_x {max_w}x{max_h}; \
            else start_x {w}x{h}; fi; \
         fi; \
         set -- $(xrandr 2>/dev/null | sed -n 's/.*maximum \\([0-9]*\\) x \\([0-9]*\\).*/\\1 \\2/p'); \
         if [ \"${{1:-0}}\" -ge {max_w} ] && [ \"${{2:-0}}\" -ge {max_h} ] && set_mode >/dev/null 2>&1; then \
            size=resizable; \
         elif [ -n \"$started\" ]; then \
            kill $xpid; while xdpyinfo >/dev/null 2>&1; do sleep 0.1; done; start_x {w}x{h}; \
         fi; ",
        set_mode = set_mode(screen),
    )
}

/// The display, then the image's desktop, printing `resizable` or `fixed` last.
/// mutter takes the largest mode there is as it starts: once it runs, the
/// display has `screen` again.
fn bootstrap_script(screen: Screen) -> String {
    format!(
        "{display}picks=; \
         if ! pgrep -x xfce4-session >/dev/null 2>&1 && ! pgrep -x mutter >/dev/null 2>&1 \
            && ! pgrep -x openbox >/dev/null 2>&1; then \
            if command -v startxfce4 >/dev/null 2>&1; then setsid startxfce4 >/tmp/desktop.log 2>&1 & \
            elif command -v mutter >/dev/null 2>&1; then \
                XDG_SESSION_TYPE=x11 setsid mutter --replace --sm-disable >/tmp/desktop.log 2>&1 & \
                picks=1; \
                rc=$(ls /home/*/.config/tint2/tint2rc 2>/dev/null | head -n 1); \
                if command -v tint2 >/dev/null 2>&1; then setsid tint2 ${{rc:+-c \"$rc\"}} >/tmp/tint2.log 2>&1 & fi; \
            elif command -v openbox >/dev/null 2>&1; then setsid openbox >/tmp/desktop.log 2>&1 & \
            fi; \
         fi; \
         if [ $picks$size = 1resizable ]; then \
            n=0; \
            until xprop -root _NET_SUPPORTING_WM_CHECK 2>/dev/null | grep -q 0x || [ $n -ge 100 ]; do \
                n=$((n+1)); sleep 0.1; \
            done; \
            set_mode >/dev/null 2>&1; \
         fi; \
         echo $size",
        display = display_script(screen),
    )
}

/// One live desktop inside an iii-sandbox microVM.
pub struct IiiSandboxHost {
    iii: Arc<IIIClient>,
    sandbox_id: String,
    /// The size it starts with, and goes back to.
    screen: Screen,
    /// The display takes another size (see [`display_script`]).
    resizable: bool,
    jpeg_quality: u8,
    command_timeout_ms: u64,
}

/// The `sandbox::create` request. A zero size leaves it to iii-sandbox's own
/// default (`default_memory_mb` / `default_cpus`), which may cap it per image.
fn create_payload(
    image: &str,
    network: bool,
    idle_timeout_secs: u64,
    memory_mb: u64,
    cpus: u64,
) -> Value {
    let mut payload = json!({
        "image": image,
        "network": network,
        "idle_timeout_secs": idle_timeout_secs,
    });
    if memory_mb > 0 {
        payload["memory_mb"] = memory_mb.into();
    }
    if cpus > 0 {
        payload["cpus"] = cpus.into();
    }
    payload
}

impl IiiSandboxHost {
    /// Boot a sandbox from `image`, bring up Xvfb at `width`x`height`, and
    /// return a ready host. On any bootstrap failure the sandbox is stopped so
    /// a failed start never leaks a live VM.
    #[allow(clippy::too_many_arguments)]
    pub async fn create(
        iii: Arc<IIIClient>,
        image: &str,
        width: u32,
        height: u32,
        jpeg_quality: u8,
        network: bool,
        idle_timeout_secs: u64,
        memory_mb: u64,
        cpus: u64,
        command_timeout_ms: u64,
    ) -> Result<Self, String> {
        let created = iii
            .call(
                CallRequest {
                    function_id: "sandbox::create".to_string(),
                    payload: create_payload(image, network, idle_timeout_secs, memory_mb, cpus),
                    action: None,
                    timeout_ms: Some(BOOT_TIMEOUT_MS),
                }
                .namespace(SANDBOX_NAMESPACE),
            )
            .await
            .map_err(|e| format!("sandbox::create({image}) failed: {e}"))?;
        let sandbox_id = created
            .get("sandbox_id")
            .and_then(Value::as_str)
            .ok_or("sandbox::create reply missing sandbox_id")?
            .to_string();

        let mut host = Self {
            iii,
            sandbox_id,
            screen: Screen { width, height },
            resizable: false,
            jpeg_quality,
            command_timeout_ms,
        };
        match host.bootstrap().await {
            Ok(resizable) => host.resizable = resizable,
            Err(e) => {
                // Best-effort teardown: a half-booted sandbox must not linger.
                let _ = host.stop_sandbox().await;
                return Err(e);
            }
        }
        Ok(host)
    }

    /// Re-attach to a sandbox that outlived a worker restart (its id was
    /// persisted). Re-runs the idempotent bootstrap; if the sandbox is gone the
    /// bootstrap exec fails and the caller drops the record.
    pub async fn attach(
        iii: Arc<IIIClient>,
        sandbox_id: String,
        width: u32,
        height: u32,
        jpeg_quality: u8,
        command_timeout_ms: u64,
    ) -> Result<Self, String> {
        let mut host = Self {
            iii,
            sandbox_id,
            screen: Screen { width, height },
            resizable: false,
            jpeg_quality,
            command_timeout_ms,
        };
        host.resizable = host.bootstrap().await?;
        Ok(host)
    }

    pub fn sandbox_id(&self) -> &str {
        &self.sandbox_id
    }

    /// Start Xvfb + the image's desktop and block until the display answers.
    /// The desktop is whichever the image ships, first found: XFCE, mutter
    /// with a tint2 panel (the Anthropic computer-use image, whose panel config
    /// with its launchers lives in its user's home), openbox; with
    /// none the screen is a bare (black) root window and windows have no frame.
    /// Detach with `setsid` (a new session, not just `nohup`): the daemon
    /// SIGKILLs the exec child's process group on host disconnect, and only a
    /// fresh session escapes that, so the display keeps running between exec
    /// calls. Idempotent: re-running against a live display only gives it its
    /// own size back, so `attach` reuses it. Answers whether the display takes
    /// another size.
    async fn bootstrap(&self) -> Result<bool, String> {
        let script = bootstrap_script(self.screen);
        let out = self
            .exec_sh(&script)
            .await
            .map_err(|e| format!("sandbox {} display bootstrap failed: {e}", self.sandbox_id))?;
        Ok(out.stdout.trim().ends_with("resizable"))
    }

    /// Run a command as a raw argv (no shell): caller text and coordinates are
    /// literal arguments, never shell-parsed. `DISPLAY` is injected so X tools
    /// target the virtual display.
    async fn exec_argv(&self, cmd: &str, args: Vec<String>) -> Result<ExecOut, String> {
        self.exec(json!({
            "sandbox_id": self.sandbox_id,
            "cmd": cmd,
            "args": args,
            "env": { "DISPLAY": DISPLAY },
            "timeout_ms": self.command_timeout_ms,
        }))
        .await
    }

    /// Run a `sh -lc` line, for the few cases that need a pipe (screenshot) or
    /// shell control flow (bootstrap). Never interpolates caller-supplied text.
    async fn exec_sh(&self, script: &str) -> Result<ExecOut, String> {
        self.exec_sh_within(script, self.command_timeout_ms).await
    }

    async fn exec_sh_within(&self, script: &str, timeout_ms: u64) -> Result<ExecOut, String> {
        self.exec(json!({
            "sandbox_id": self.sandbox_id,
            "cmd": "sh",
            "args": ["-lc", script],
            "env": { "DISPLAY": DISPLAY },
            "timeout_ms": timeout_ms,
        }))
        .await
    }

    async fn exec(&self, payload: Value) -> Result<ExecOut, String> {
        let within = payload["timeout_ms"]
            .as_u64()
            .unwrap_or(self.command_timeout_ms);
        let v = self
            .iii
            .call(
                CallRequest {
                    function_id: "sandbox::exec".to_string(),
                    payload,
                    action: None,
                    // Give the bus a margin over the daemon's own exec deadline.
                    timeout_ms: Some(within + 5_000),
                }
                .namespace(SANDBOX_NAMESPACE),
            )
            .await
            .map_err(|e| format!("sandbox::exec failed: {e}"))?;
        ExecOut::from_reply(&v)
    }

    async fn stop_sandbox(&self) -> Result<(), String> {
        self.iii
            .call(
                CallRequest {
                    function_id: "sandbox::stop".to_string(),
                    payload: json!({ "sandbox_id": self.sandbox_id }),
                    action: None,
                    timeout_ms: Some(self.command_timeout_ms),
                }
                .namespace(SANDBOX_NAMESPACE),
            )
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Type `text` without any call holding it: see the module's notes.
    async fn type_privately(&self, how: &str, text: &str) -> Result<(), String> {
        let made = self
            .exec_sh(&format!("umask 077; mktemp -d {TYPE_DIR}XXXXXXXXXX"))
            .await?;
        let dir = made.stdout.trim();
        // It goes to `rm -rf`: nothing but the folder just made.
        if !dir
            .strip_prefix(TYPE_DIR)
            .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric()))
        {
            return Err("the sandbox could not make a private folder to type from".to_string());
        }
        let typed = async {
            self.write_file(&format!("{dir}/text"), text).await?;
            self.exec_argv(
                "sh",
                ["-c", TYPE_SCRIPT, "sh", dir, how]
                    .map(str::to_string)
                    .to_vec(),
            )
            .await
        }
        .await;
        if typed.is_err() {
            // The script may never have run.
            let _ = self
                .exec_argv("rm", vec!["-rf".to_string(), dir.to_string()])
                .await;
        }
        typed.map(|_| ())
    }

    /// Write a guest file only its owner reads. The content goes on a stream:
    /// the call holds the stream's reference, not the text.
    async fn write_file(&self, path: &str, text: &str) -> Result<(), String> {
        self.iii
            .call(
                CallRequest {
                    function_id: "sandbox::fs::write".to_string(),
                    payload: json!({
                        "sandbox_id": self.sandbox_id,
                        "path": path,
                        "mode": "0600",
                        "content": InputStream::from_bytes(text.as_bytes().to_vec()),
                    }),
                    action: None,
                    timeout_ms: Some(self.command_timeout_ms + 5_000),
                }
                .namespace(SANDBOX_NAMESPACE),
            )
            .await
            .map(|_| ())
            .map_err(|e| format!("sandbox::fs::write failed: {e}"))
    }

    /// Move the pointer, then click `button` `count` times.
    async fn click_at(&self, x: i64, y: i64, button: &str, count: u32) -> Result<(), String> {
        let mut args = vec![
            "mousemove".to_string(),
            clamp(x),
            clamp(y),
            "click".to_string(),
        ];
        if count > 1 {
            args.push("--repeat".to_string());
            args.push(count.to_string());
            args.push("--delay".to_string());
            args.push("40".to_string());
        }
        args.push(button.to_string());
        self.exec_argv("xdotool", args).await.map(|_| ())
    }

    /// Spin the wheel `button` `count` times at the current pointer position.
    /// The count is capped: a caller asking for thousands of notches would
    /// otherwise hold the exec open until it times out.
    async fn wheel(&self, x: i64, y: i64, button: &str, count: i64) -> Result<(), String> {
        if count <= 0 {
            return Ok(());
        }
        let count = count.min(MAX_WHEEL_NOTCHES);
        self.exec_argv(
            "xdotool",
            vec![
                "mousemove".to_string(),
                clamp(x),
                clamp(y),
                "click".to_string(),
                "--repeat".to_string(),
                count.to_string(),
                button.to_string(),
            ],
        )
        .await
        .map(|_| ())
    }
}

#[async_trait]
impl Driver for IiiSandboxHost {
    async fn screen_size(&self) -> Result<Screen, String> {
        // Set at boot; no round-trip needed.
        Ok(self.screen)
    }

    fn resizable(&self) -> bool {
        self.resizable
    }

    async fn resize(&self, screen: Screen) -> Result<(), String> {
        // Everybody waits for it: it takes milliseconds, or something is wrong.
        let within = self.command_timeout_ms.min(RESIZE_MS);
        self.exec_sh_within(&format!("{}set_mode", set_mode(screen)), within)
            .await
            .map(|_| ())
            .map_err(|e| format!("the desktop kept its size: {e}"))
    }

    async fn screenshot(&self) -> Result<Shot, String> {
        let script = format!(
            "import -window root -quality {q} jpg:- | base64 -w0",
            q = self.jpeg_quality
        );
        let out = self.exec_sh(&script).await?;
        Ok(Shot::new(decode_jpeg(&out)?))
    }

    async fn left_click(&self, x: i64, y: i64) -> Result<(), String> {
        self.click_at(x, y, "1", 1).await
    }

    async fn right_click(&self, x: i64, y: i64) -> Result<(), String> {
        self.click_at(x, y, "3", 1).await
    }

    async fn double_click(&self, x: i64, y: i64) -> Result<(), String> {
        self.click_at(x, y, "1", 2).await
    }

    async fn move_cursor(&self, x: i64, y: i64) -> Result<(), String> {
        self.exec_argv("xdotool", vec!["mousemove".to_string(), clamp(x), clamp(y)])
            .await
            .map(|_| ())
    }

    async fn scroll(&self, x: i64, y: i64, scroll_x: i64, scroll_y: i64) -> Result<(), String> {
        // X wheel buttons: 4 up, 5 down, 6 left, 7 right. Positive scroll_y
        // scrolls down (matches the act default), positive scroll_x right.
        if scroll_y > 0 {
            self.wheel(x, y, "5", scroll_y).await?;
        } else if scroll_y < 0 {
            self.wheel(x, y, "4", -scroll_y).await?;
        }
        if scroll_x > 0 {
            self.wheel(x, y, "7", scroll_x).await?;
        } else if scroll_x < 0 {
            self.wheel(x, y, "6", -scroll_x).await?;
        }
        Ok(())
    }

    async fn drag(&self, from: (i64, i64), to: (i64, i64), button: &str) -> Result<(), String> {
        let b = button_number(button);
        self.exec_argv(
            "xdotool",
            vec![
                "mousemove".to_string(),
                clamp(from.0),
                clamp(from.1),
                "mousedown".to_string(),
                b.to_string(),
                "mousemove".to_string(),
                clamp(to.0),
                clamp(to.1),
                "mouseup".to_string(),
                b.to_string(),
            ],
        )
        .await
        .map(|_| ())
    }

    async fn type_text(&self, text: &str) -> Result<(), String> {
        self.type_privately("type", text).await
    }

    async fn keypress(&self, keys: &[String]) -> Result<(), String> {
        let combo = keys
            .iter()
            .map(|k| map_key(k))
            .collect::<Vec<_>>()
            .join("+");
        if let Press::Characters(_) = Press::of(keys) {
            return self.type_privately("key", &combo).await;
        }
        self.exec_argv(
            "xdotool",
            vec!["key".to_string(), "--clearmodifiers".to_string(), combo],
        )
        .await
        .map(|_| ())
    }

    async fn close(&self) -> Result<(), String> {
        // Idempotent: a stop against an already-reaped sandbox is a success.
        match self.stop_sandbox().await {
            Ok(()) => Ok(()),
            Err(e) => {
                tracing::warn!(sandbox = %self.sandbox_id, error = %e, "sandbox stop failed on close; the VM may still be running");
                Ok(())
            }
        }
    }
}

/// The JPEG a screenshot's base64 stdout carries.
fn decode_jpeg(out: &ExecOut) -> Result<Vec<u8>, String> {
    let b64 = out.stdout.trim();
    if b64.is_empty() {
        return Err(format!(
            "screenshot: empty capture (stderr: {})",
            out.stderr.trim()
        ));
    }
    let bytes = STANDARD
        .decode(b64)
        .map_err(|e| format!("screenshot: invalid base64 from guest: {e}"))?;
    if bytes.is_empty() {
        return Err("screenshot: guest returned an empty image".to_string());
    }
    // An adapter that does not flag a cut output (contract 1.0) still cuts it
    // at its cap, on a base64 boundary: only the missing end-of-image shows it.
    if !bytes.ends_with(&[0xFF, 0xD9]) {
        return Err(format!(
            "screenshot: the guest's JPEG ends after {} bytes without its end marker, \
             likely cut at sandbox::exec's output cap; lower screenshot_quality for a \
             smaller capture",
            bytes.len()
        ));
    }
    Ok(bytes)
}

/// The subset of a `sandbox::exec` reply we act on.
#[derive(Debug)]
struct ExecOut {
    stdout: String,
    stderr: String,
}

impl ExecOut {
    fn from_reply(v: &Value) -> Result<Self, String> {
        let stdout = v
            .get("stdout")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let stderr = v
            .get("stderr")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let exit_code = v.get("exit_code").and_then(Value::as_i64);
        let success = v
            .get("success")
            .and_then(Value::as_bool)
            .unwrap_or(exit_code == Some(0));
        if !success {
            let code = exit_code.unwrap_or(-1);
            let detail = if !stderr.trim().is_empty() {
                stderr.trim()
            } else {
                stdout.trim()
            };
            return Err(format!("guest command exited {code}: {detail}"));
        }
        // Only a screenshot prints this much; a cut one decodes to a broken JPEG.
        if v.get("stdout_truncated").and_then(Value::as_bool) == Some(true) {
            return Err(format!(
                "guest output was cut at sandbox::exec's output cap after {} bytes; \
                 lower screenshot_quality for a smaller capture",
                stdout.len()
            ));
        }
        Ok(Self { stdout, stderr })
    }
}

/// Clamp a coordinate to a non-negative integer string for xdotool.
fn clamp(v: i64) -> String {
    v.max(0).to_string()
}

/// X button number for a named mouse button.
fn button_number(button: &str) -> u8 {
    match button {
        "right" => 3,
        "middle" => 2,
        _ => 1,
    }
}

/// Map a caller key name onto the X keysym `xdotool key` expects. Unknown
/// single names pass through (a literal char or an already-valid keysym).
fn map_key(key: &str) -> String {
    match key.to_ascii_lowercase().as_str() {
        "enter" | "return" => "Return",
        "esc" | "escape" => "Escape",
        "tab" => "Tab",
        "space" | "spacebar" => "space",
        "backspace" => "BackSpace",
        "delete" | "del" => "Delete",
        "up" | "arrowup" => "Up",
        "down" | "arrowdown" => "Down",
        "left" | "arrowleft" => "Left",
        "right" | "arrowright" => "Right",
        "home" => "Home",
        "end" => "End",
        "pageup" | "pgup" => "Prior",
        "pagedown" | "pgdn" => "Next",
        "ctrl" | "control" => "ctrl",
        "alt" | "option" => "alt",
        "shift" => "shift",
        "cmd" | "command" | "super" | "meta" | "win" => "super",
        _ => return key.to_string(),
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_create_request_sizes_the_vm_and_zero_takes_the_sandbox_default() {
        let sized = create_payload("desktop", true, 60, 2048, 2);
        assert_eq!(
            sized,
            json!({"image": "desktop", "network": true, "idle_timeout_secs": 60,
                   "memory_mb": 2048, "cpus": 2})
        );
        let default = create_payload("desktop", false, 60, 0, 0);
        assert!(default.get("memory_mb").is_none() && default.get("cpus").is_none());
    }

    #[test]
    fn the_display_starts_large_keeps_its_modes_and_falls_back_to_a_fixed_one() {
        let screen = Screen {
            width: 1280,
            height: 800,
        };
        let script = display_script(screen);
        assert!(script.contains("-noreset"), "{script}");
        assert!(script.contains("start_x 2048x2048"), "{script}");
        assert!(script.contains("else start_x 1280x800"), "{script}");
        assert!(
            script.contains("--newmode iii-1280x800 60 1280 1280 1280 1280 800 800 800 800"),
            "{script}"
        );
        // mutter takes the largest mode: it is set again once mutter runs.
        let all = bootstrap_script(screen);
        let started = all.find("setsid mutter").unwrap();
        assert!(all[started..].contains("set_mode >/dev/null"), "{all}");
        // A configured size past the usual maximum gets a maximum of its own.
        let wide = display_script(Screen {
            width: 3840,
            height: 1080,
        });
        assert!(wide.contains("start_x 3840x2048"), "{wide}");
        // The guest runs it with `sh`: it must at least parse.
        let parsed = std::process::Command::new("sh")
            .args(["-n", "-c", &bootstrap_script(screen)])
            .status();
        if let Ok(status) = parsed {
            assert!(status.success(), "{script}");
        }
    }

    #[test]
    fn clamp_floors_negatives() {
        assert_eq!(clamp(-5), "0");
        assert_eq!(clamp(0), "0");
        assert_eq!(clamp(1280), "1280");
    }

    #[test]
    fn button_number_maps_names() {
        assert_eq!(button_number("left"), 1);
        assert_eq!(button_number("middle"), 2);
        assert_eq!(button_number("right"), 3);
        assert_eq!(button_number("weird"), 1);
    }

    #[test]
    fn map_key_normalizes_common_names() {
        assert_eq!(map_key("enter"), "Return");
        assert_eq!(map_key("Escape"), "Escape");
        assert_eq!(map_key("cmd"), "super");
        assert_eq!(map_key("ctrl"), "ctrl");
        assert_eq!(map_key("a"), "a");
        assert_eq!(map_key("F5"), "F5");
    }

    #[test]
    fn exec_out_flags_nonzero_exit() {
        let ok = ExecOut::from_reply(&json!({ "stdout": "hi", "exit_code": 0, "success": true }));
        assert!(ok.is_ok());
        let bad = ExecOut::from_reply(
            &json!({ "stdout": "", "stderr": "boom", "exit_code": 2, "success": false }),
        );
        let err = bad.unwrap_err();
        assert!(err.contains("exited 2"), "{err}");
        assert!(err.contains("boom"), "{err}");
    }

    /// A JPEG cut short with no flag saying so (a contract 1.0 adapter) fails.
    #[test]
    fn a_jpeg_without_its_end_marker_is_refused() {
        let out = |bytes: &[u8]| ExecOut {
            stdout: STANDARD.encode(bytes),
            stderr: String::new(),
        };
        let whole = [0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0xFF, 0xD9];
        assert_eq!(decode_jpeg(&out(&whole)).unwrap(), whole);
        let err = decode_jpeg(&out(&whole[..6])).unwrap_err();
        assert!(err.contains("screenshot_quality"), "{err}");
    }

    #[test]
    fn exec_out_rejects_output_cut_at_the_cap() {
        let cut = ExecOut::from_reply(&json!({
            "stdout": "/9j/4AAQ", "exit_code": 0, "success": true, "stdout_truncated": true,
        }));
        let err = cut.unwrap_err();
        assert!(err.contains("output cap"), "{err}");
        assert!(err.contains("screenshot_quality"), "{err}");
        let whole = ExecOut::from_reply(&json!({
            "stdout": "/9j/4AAQ", "exit_code": 0, "success": true, "stdout_truncated": false,
        }));
        assert!(whole.is_ok());
    }

    #[test]
    fn exec_out_infers_success_from_exit_code() {
        // No explicit success flag: fall back to exit_code == 0.
        let ok = ExecOut::from_reply(&json!({ "stdout": "x", "exit_code": 0 }));
        assert!(ok.is_ok());
        let bad = ExecOut::from_reply(&json!({ "stderr": "no", "exit_code": 1 }));
        assert!(bad.is_err());
    }

    /// With an `xdotool` that tells what it finds.
    #[cfg(unix)]
    #[test]
    fn what_is_typed_is_off_the_disk_before_the_first_letter() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("iii-type-{}", std::process::id()));
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let xdotool = bin.join("xdotool");
        std::fs::write(
            &xdotool,
            "#!/bin/sh\n[ -e \"$FOLDER\" ] && echo still there\necho \"$@\"\n[ \"$1\" = key ] || cat\n",
        )
        .unwrap();
        std::fs::set_permissions(&xdotool, PermissionsExt::from_mode(0o755)).unwrap();
        for (how, text, said) in [
            (
                "type",
                "caixa 14\nção",
                "type --clearmodifiers --file -\ncaixa 14\nção",
            ),
            ("key", "ctrl+c", "key --clearmodifiers ctrl+c\n"),
        ] {
            let folder = root.join(how);
            std::fs::create_dir(&folder).unwrap();
            std::fs::write(folder.join("text"), text).unwrap();
            let path = std::env::var("PATH").unwrap();
            let ran = std::process::Command::new("sh")
                .args(["-c", TYPE_SCRIPT, "sh"])
                .arg(&folder)
                .arg(how)
                .env("PATH", format!("{}:{path}", bin.display()))
                .env("FOLDER", &folder)
                .output()
                .unwrap();
            assert_eq!(String::from_utf8(ran.stdout).unwrap(), said);
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
}

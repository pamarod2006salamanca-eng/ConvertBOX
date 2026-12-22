//! Ejecuta programas externos: sin shell, con cancelación y lectura en directo.

use crate::{Error, JobContext, Result};
use std::{collections::VecDeque, ffi::OsStr, path::Path, process::Stdio};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, BufReader},
    process::Command,
};

const STDERR_TAIL: usize = 12;

pub fn command(program: &Path) -> Command {
    let mut cmd = Command::new(program);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    cmd
}

/// Ejecuta y entrega cada línea de la salida estándar. Si falla, el error lleva
/// las últimas líneas que escribió el programa.
pub async fn run(
    name: &str,
    mut cmd: Command,
    ctx: &JobContext,
    mut on_line: impl FnMut(&str) + Send,
) -> Result<()> {
    ctx.check()?;
    let mut child = cmd.spawn().map_err(|e| Error::engine(name, format!("no se pudo iniciar: {e}")))?;
    let stdout = child.stdout.take().expect("stdout redirigido");
    let stderr = child.stderr.take().expect("stderr redirigido");
    let tail = tokio::spawn(read_tail(stderr));

    let work = async {
        let mut reader = BufReader::new(stdout);
        let mut buf = Vec::new();
        while reader.read_until(b'\n', &mut buf).await? > 0 {
            on_line(String::from_utf8_lossy(&buf).trim_end());
            buf.clear();
        }
        child.wait().await
    };
    let status = tokio::select! {
        status = work => status?,
        // Al soltar `child`, `kill_on_drop` lo detiene.
        _ = ctx.cancel.cancelled() => {
            let _ = child.kill().await;
            return Err(Error::Cancelled);
        }
    };
    if status.success() {
        return Ok(());
    }
    let detail = tail.await.unwrap_or_default();
    Err(Error::engine(name, if detail.is_empty() { status.to_string() } else { detail }))
}

/// Ejecuta y devuelve toda la salida estándar.
pub async fn capture<S: AsRef<OsStr>>(name: &str, program: &Path, args: &[S], ctx: &JobContext) -> Result<String> {
    let mut cmd = command(program);
    cmd.args(args);
    let mut out = String::new();
    run(name, cmd, ctx, |line| {
        out.push_str(line);
        out.push('\n');
    })
    .await?;
    Ok(out)
}

async fn read_tail(stream: impl AsyncRead + Unpin) -> String {
    let mut reader = BufReader::new(stream);
    let mut tail = VecDeque::with_capacity(STDERR_TAIL + 1);
    let mut buf = Vec::new();
    while matches!(reader.read_until(b'\n', &mut buf).await, Ok(n) if n > 0) {
        let line = String::from_utf8_lossy(&buf).trim().to_string();
        if !line.is_empty() {
            tail.push_back(line);
            if tail.len() > STDERR_TAIL {
                tail.pop_front();
            }
        }
        buf.clear();
    }
    Vec::from(tail).join("\n")
}

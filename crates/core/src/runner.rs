//! Ejecuta programas externos: sin shell, con cancelación y lectura en directo.

use crate::{Error, JobContext, Result, locate};
use std::{collections::VecDeque, ffi::OsStr, path::Path, process::Stdio};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, BufReader},
    process::Command,
};

const STDERR_TAIL: usize = 12;

pub fn command(program: &Path) -> Command {
    let mut cmd = Command::new(program);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    // Ajuste solo para esta app: está en `src-tauri/Info.plist`.
    cmd.env_remove("MallocLargeCache").envs(locate::environment());
    // Grupo propio, para poder detener también a los programas que lance.
    #[cfg(unix)]
    cmd.process_group(0);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    cmd
}

/// Ejecuta y entrega cada línea de la salida estándar, contando también como
/// final de línea los retrocesos con los que se redibuja el progreso. Si falla, el error lleva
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
    #[cfg(unix)]
    let group = child.id().map(|id| id as i32);

    let work = async {
        let mut reader = BufReader::new(stdout);
        let mut line = Vec::new();
        loop {
            let chunk = reader.fill_buf().await?;
            if chunk.is_empty() {
                break;
            }
            for &byte in chunk {
                if !matches!(byte, b'\n' | b'\r' | 8) {
                    line.push(byte);
                } else if !line.is_empty() {
                    on_line(String::from_utf8_lossy(&line).trim_end());
                    line.clear();
                }
            }
            let read = chunk.len();
            reader.consume(read);
        }
        if !line.is_empty() {
            on_line(String::from_utf8_lossy(&line).trim_end());
        }
        child.wait().await
    };
    let status = tokio::select! {
        status = work => status?,
        _ = ctx.cancel.cancelled() => {
            #[cfg(unix)]
            if let Some(group) = group {
                // SAFETY: `kill` solo envía una señal, y el grupo es el que creó `command`.
                unsafe { libc::kill(-group, libc::SIGKILL) };
            }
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

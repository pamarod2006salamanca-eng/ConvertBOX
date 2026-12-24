//! Descargas de motores y modelos, siempre con su huella comprobada.

use crate::{Error, JobContext, Result, locate, runner};
use sha2::{Digest, Sha256};
use std::{fs, io::Read, path::{Path, PathBuf}, time::Duration};

/// Un archivo de una versión concreta: la dirección no cambia de contenido.
#[derive(Debug, Clone)]
pub struct File<'a> {
    pub name: &'a str,
    /// Si la primera dirección falla, se prueba la siguiente.
    pub urls: &'a [&'a str],
    pub bytes: u64,
    pub sha256: &'a str,
}

/// Órdenes comunes para `curl`, que trae macOS. `-q` ignora la configuración del usuario.
fn curl() -> Result<tokio::process::Command> {
    let mut cmd = runner::command(&locate::system("curl").ok_or_else(|| Error::EngineMissing("curl".into()))?);
    cmd.args(["-q", "--fail", "--silent", "--show-error", "--location", "--proto", "=https", "--proto-redir", "=https"]);
    cmd.args(["--connect-timeout", "20", "--speed-limit", "1000", "--speed-time", "60"]);
    Ok(cmd)
}

/// Lee un texto corto.
pub async fn text(url: &str, ctx: &JobContext) -> Result<String> {
    let mut cmd = curl()?;
    cmd.args(["--max-time", "20", "--max-filesize", "2000000", "--url", url]);
    let mut out = String::new();
    runner::run("Descarga", cmd, ctx, |line| {
        out.push_str(line);
        out.push('\n');
    })
    .await?;
    Ok(out)
}

/// Deja el archivo en `dir`. Lo descargado se conserva si se interrumpe, y la
/// próxima vez continúa desde ahí.
pub async fn file(file: &File<'_>, dir: &Path, ctx: &JobContext, progress: impl Fn(u64)) -> Result<PathBuf> {
    let part = dir.join(format!("{}.part", file.name));
    let size = || part.metadata().map_or(0, |m| m.len());
    if size() > file.bytes {
        fs::remove_file(&part)?;
    }
    for (i, url) in file.urls.iter().enumerate() {
        if size() == file.bytes {
            break;
        }
        let mut cmd = curl()?;
        cmd.args(["--retry", "3", "--max-filesize", &file.bytes.to_string(), "--continue-at", "-", "--output"]).arg(&part).args(["--url", url]);
        let watch = async {
            loop {
                progress(size());
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        };
        tokio::select! {
            done = runner::run("Descarga", cmd, ctx, |_| {}) => match done {
                Ok(()) => {}
                Err(Error::Engine { .. }) if i + 1 < file.urls.len() => continue,
                Err(Error::Engine { detail, .. }) => {
                    return Err(Error::Invalid(format!("No se pudo descargar. Al reintentar, seguirá donde se quedó.\n{detail}")));
                }
                Err(e) => return Err(e),
            },
            () = watch => {}
        }
    }
    progress(file.bytes);
    let copy = part.clone();
    let hash = tokio::task::spawn_blocking(move || sha256(&copy)).await.map_err(|e| Error::engine("Descarga", e))??;
    if hash != file.sha256 {
        fs::remove_file(&part)?;
        return Err(Error::Invalid("Lo descargado no es lo esperado y se ha descartado. Vuelve a intentarlo.".into()));
    }
    ctx.check()?;
    let done = dir.join(file.name);
    fs::rename(&part, &done)?;
    Ok(done)
}

fn sha256(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1 << 20];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            return Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect());
        }
        hash.update(&buffer[..n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMALL: File = File { name: "a", urls: &["https://localhost:1/a"], bytes: 4, sha256: "88d4266fd4e6338d13b845fcf289579d209c897823b9217da3e161936f031589" };

    #[tokio::test]
    async fn solo_acepta_el_archivo_esperado() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("a.part");
        // Del tamaño justo, pero con otro contenido.
        fs::write(&part, "abcx").unwrap();
        let e = file(&SMALL, dir.path(), &JobContext::silent(), |_| {}).await.unwrap_err();
        assert!(e.to_string().contains("no es lo esperado"), "{e}");
        assert!(!part.exists() && !dir.path().join("a").exists());
        // Lo que ya se bajó bien no se vuelve a pedir.
        fs::write(&part, "abcd").unwrap();
        file(&SMALL, dir.path(), &JobContext::silent(), |_| {}).await.unwrap();
        assert_eq!(fs::read(dir.path().join("a")).unwrap(), b"abcd");
        assert!(!part.exists());
    }
}

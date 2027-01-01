use super::{App, Location, text_app};
use anyhow::{Context, Result, ensure};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plugin {
    pub(super) name: String,
    pub(super) extensions: Vec<String>,
    command: Vec<String>,
    output: String,
    #[serde(skip)]
    dir: PathBuf,
}
impl Plugin {
    pub fn discover(dir: &Path) -> Result<Vec<Self>> {
        let mut plugins = Vec::new();
        if !dir.try_exists()? {
            return Ok(plugins);
        }
        for file in std::fs::read_dir(dir)? {
            let file = file?.path();
            if file.extension().is_none_or(|e| e != "json") {
                continue;
            }
            ensure!(file.is_file(), "Not a regular plugin manifest");
            let manifest = std::fs::File::open(&file)?;
            let mut data = Vec::new();
            std::io::Read::read_to_end(&mut std::io::Read::take(manifest, 65537), &mut data)?;
            ensure!(data.len() <= 65536, "Plugin manifest exceeds 64 KiB");
            let mut p: Self =
                serde_json::from_slice(&data).with_context(|| file.display().to_string())?;
            ensure!(
                !p.command.is_empty()
                    && !p.command[0].is_empty()
                    && matches!(p.output.as_str(), "markdown" | "text"),
                "Invalid plugin {}",
                file.display()
            );
            p.dir = dir.canonicalize()?;
            plugins.push(p)
        }
        plugins.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(plugins)
    }
    pub(super) fn run(
        &self,
        loc: &Location,
        bytes: Vec<u8>,
        task: &crate::jobs::Task,
    ) -> Result<App> {
        ensure!(bytes.len() <= 8 << 20, "Plugin input exceeds 8 MiB");
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let text = rt.block_on(async {
            let mut child = tokio::process::Command::new(&self.command[0])
                .args(&self.command[1..])
                .current_dir(&self.dir)
                .env("TDESK_NAME", loc.name())
                .env("TDESK_API", "1")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .spawn()?;
            let mut input = child.stdin.take().unwrap();
            let mut out = child.stdout.take().unwrap().take((2 << 20) + 1);
            let mut io = Box::pin(tokio::time::timeout(Duration::from_secs(15), async move {
                let writer = tokio::spawn(async move { input.write_all(&bytes).await });
                let mut data = Vec::new();
                out.read_to_end(&mut data).await?;
                ensure!(data.len() <= 2 << 20, "Plugin output exceeds 2 MiB");
                let exit = child.wait().await?;
                ensure!(exit.success(), "Plugin exited with {exit}");
                writer.await??;
                Ok::<_, anyhow::Error>(String::from_utf8(data)?)
            }));
            loop {
                if let Ok(result) = tokio::time::timeout(Duration::from_millis(100), &mut io).await
                {
                    return result.context("Plugin timeout")?;
                }
                task.check()?;
            }
        })?;
        Ok(text_app(
            loc.clone(),
            text,
            if self.output == "markdown" {
                "md"
            } else {
                "txt"
            }
            .into(),
            true,
        ))
    }
}

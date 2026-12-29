//! The shell loads the user's PATH. The transcript is data, never shell source.
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Result, ensure};
use saturn_base::argv::split_words;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

use super::{last_line, strip_ansi};

const OUTPUT_LIMIT: usize = 1024 * 1024;
const ERROR_TAIL: usize = 8 * 1024;

fn argv(template: &str, prompt: &str) -> Result<(Vec<String>, bool)> {
    let mut words = split_words(template)?;
    ensure!(
        words
            .first()
            .is_some_and(|s| !s.is_empty() && !s.starts_with('-')),
        "Choose a summary command"
    );
    let mut argument = false;
    for i in 0..words.len() {
        if words[i].contains("{prompt}") {
            let previous = i
                .checked_sub(1)
                .and_then(|n| words.get(n))
                .map(String::as_str);
            ensure!(
                i > 0
                    && matches!(words[i].as_str(), "{prompt}" | "--prompt={prompt}")
                    && !matches!(
                        previous,
                        Some("-c" | "-lc" | "-ec" | "-e" | "--eval" | "--command")
                    ),
                "Use {{prompt}} as a separate argument, or read the prompt on stdin"
            );
            ensure!(!argument, "Use only one {{prompt}} argument");
            words[i] = words[i].replace("{prompt}", prompt);
            argument = true;
        }
    }
    Ok((words, argument))
}

/// A process group per invocation. Wait for the pipes before reaping the
/// group leader so its id cannot be recycled while a child keeps a pipe open.
struct RunningGroup(Option<i32>);

impl Drop for RunningGroup {
    fn drop(&mut self) {
        if let Some(pid) = self.0.filter(|&pid| pid > 1) {
            // SAFETY: this is the private process group of our unreaped child.
            unsafe { libc::kill(-pid, libc::SIGKILL) };
        }
    }
}

async fn output(pipe: impl AsyncRead + Unpin) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    pipe.take(OUTPUT_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .await?;
    ensure!(bytes.len() <= OUTPUT_LIMIT, "Summary exceeds 1 MiB");
    Ok(bytes)
}

async fn diagnostics(mut pipe: impl AsyncRead + Unpin) -> Result<Vec<u8>> {
    let mut tail = Vec::new();
    let mut chunk = [0; ERROR_TAIL];
    loop {
        let n = pipe.read(&mut chunk).await?;
        if n == 0 {
            return Ok(tail);
        }
        let discard = (tail.len() + n).saturating_sub(ERROR_TAIL);
        tail.drain(..discard);
        tail.extend_from_slice(&chunk[..n]);
    }
}

/// Run the configured login shell with a fixed dispatch script. The prompt
/// goes through stdin unless the template requests a literal argv position.
pub async fn run_summarizer(
    template: &str,
    prompt: &str,
    shell: &str,
    cwd: &str,
    timeout: Duration,
) -> Result<String> {
    let (argv, argument) = argv(template, prompt)?;
    let mut command = Command::new(shell);
    match Path::new(shell).file_name().and_then(|n| n.to_str()) {
        Some("fish") => command.args(["-lc", "exec $argv"]),
        Some("csh" | "tcsh") => command.args(["-lc", "exec $argv:q"]),
        _ => command.args(["-lc", r#"exec "$@""#, "saturn-settle"]),
    };
    let mut child = command
        .args(argv)
        .current_dir(cwd)
        .env("SATURN_SETTLE", "1")
        .process_group(0)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut group = RunningGroup(child.id().and_then(|p| i32::try_from(p).ok()));
    let mut stdin = child.stdin.take().expect("piped stdin");
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let run = async {
        let feed = async move {
            if !argument {
                // A short reader (e.g. head) may close its stdin before we finish.
                if let Err(e) = stdin.write_all(prompt.as_bytes()).await
                    && e.kind() != std::io::ErrorKind::BrokenPipe
                {
                    return Err(e.into());
                }
            }
            drop(stdin);
            Ok(())
        };
        let ((), out, err) = tokio::try_join!(feed, output(stdout), diagnostics(stderr))?;
        let status = child.wait().await?;
        group.0 = None;
        Ok::<_, anyhow::Error>((out, err, status))
    };
    let result = tokio::time::timeout(timeout, run).await;
    if !matches!(&result, Ok(Ok(_))) {
        drop(group);
        let _ = child.wait().await;
    }
    let (out, err, status) = result.map_err(|_| {
        anyhow::anyhow!(
            "summarizer timed out after {}s",
            timeout.as_secs_f64().round()
        )
    })??;
    let text = strip_ansi(&String::from_utf8_lossy(&out))
        .trim()
        .to_string();
    if status.success() && !text.is_empty() {
        return Ok(text);
    }
    let mut msg = last_line(&String::from_utf8_lossy(&err));
    if status.success() && msg.is_empty() {
        anyhow::bail!("summarizer produced no output");
    }
    if msg.is_empty() {
        msg = format!(
            "summarizer exited {}",
            status.code().map_or("null".into(), |c| c.to_string())
        );
    }
    anyhow::bail!("{}", msg.chars().take(300).collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn the_prompt_is_never_an_executable_or_inline_shell_script() {
        let prompt = "a 'quote'\nÐ ø ; $1 $(touch surprise)";
        for template in [
            "",
            "{prompt}",
            "sh -c '{prompt}'",
            "sh -lc 'echo {prompt}'",
            "python -c {prompt}",
            "node --eval={prompt}",
            "tool {prompt} {prompt}",
        ] {
            assert!(argv(template, prompt).is_err(), "{template}");
        }
        let (actual, uses_arg) = argv("agent --prompt={prompt}", prompt).unwrap();
        assert!(uses_arg);
        assert_eq!(actual[1], format!("--prompt={prompt}"));
        let (actual, uses_arg) = argv("sh -c 'printf %s \"$1\"' task {prompt}", prompt).unwrap();
        assert!(uses_arg);
        assert_eq!(actual[2], "printf %s \"$1\"");
        assert_eq!(actual[4], prompt);
    }

    #[tokio::test]
    async fn large_inputs_and_errors_do_not_deadlock_or_hide_the_last_diagnostic() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let cwd = temp.path().to_str().unwrap();
        let limit = Duration::from_secs(8);
        let input = "ø".repeat(512 * 1024);
        let command =
            "sh -c 'head -c 100000 /dev/zero >&2; cat >/dev/null; echo Final-error >&2; exit 7'";
        let error = run_summarizer(command, &input, "/bin/sh", cwd, limit)
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), "Final-error");
        let too_much = run_summarizer("head -c 1048577 /dev/zero", "x", "/bin/sh", cwd, limit)
            .await
            .unwrap_err();
        assert!(too_much.to_string().contains("exceeds 1 MiB"));
        let empty = run_summarizer("true", "x", "/bin/sh", cwd, limit)
            .await
            .unwrap_err();
        assert!(empty.to_string().contains("no output"));
        Ok(())
    }

    #[tokio::test]
    async fn timeout_cancels_descendants_even_after_the_leader_exits() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let cwd = temp.path().to_str().unwrap();
        let cmd = "sh -c 'touch started; (sleep 0.6; echo unexpected > escaped) & exit 0'";
        let result = run_summarizer(cmd, "x", "/bin/sh", cwd, Duration::from_millis(300)).await;
        assert!(result.unwrap_err().to_string().contains("timed out"));
        assert!(fs::metadata(temp.path().join("started")).is_ok());
        tokio::time::sleep(Duration::from_millis(550)).await;
        assert!(!temp.path().join("escaped").exists());
        Ok(())
    }
}

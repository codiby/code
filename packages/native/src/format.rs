//! Small formatting helpers shared by the views.

pub(crate) fn short_cwd(cwd: &str) -> String {
    cwd.rsplit('/').find(|p| !p.is_empty()).unwrap_or(cwd).to_owned()
}

pub(crate) fn home_relative(cwd: &str) -> String {
    match std::env::var("HOME") {
        Ok(h) if cwd.starts_with(&h) => cwd[h.len()..].trim_start_matches('/').to_owned(),
        _ => cwd.to_owned(),
    }
}

pub(crate) fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// `claude-opus-5-5` → `Opus 5.5`; anything unrecognised passes through.
pub(crate) fn model_name(id: &str) -> String {
    let lower = id.to_lowercase();
    for fam in ["opus", "sonnet", "haiku", "fable"] {
        if let Some(pos) = lower.find(fam) {
            let rest: Vec<&str> = lower[pos + fam.len()..].split(['-', '[']).filter(|p| p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty()).take(2).collect();
            let ver = rest.join(".");
            return if ver.is_empty() { capitalize(fam) } else { format!("{} {}", capitalize(fam), ver) };
        }
    }
    id.to_owned()
}

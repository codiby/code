//! Language names for fenced code (ports of `lib/detect-language.ts` and the
//! alias table in `lib/highlight.ts`). The web renders a fence's label with
//! the Prism grammar key it resolved to, so the same keys are kept here.

use std::sync::LazyLock;

use regex::Regex;

/// Grammars the web bundle loads, under every key Prism registers them.
const PRISM_KEYS: &[&str] = &[
    "markup", "html", "mathml", "svg", "xml", "ssml", "atom", "rss", "css", "clike", "javascript", "js", "typescript", "ts", "jsx", "tsx",
    "json", "webmanifest", "bash", "sh", "shell", "python", "py", "yaml", "yml", "sql", "go", "rust", "diff", "markdown", "md",
];

fn alias(lang: &str) -> &str {
    match lang {
        "ts" => "typescript",
        "js" => "javascript",
        "sh" | "shell" | "zsh" | "console" => "bash",
        "py" => "python",
        "yml" => "yaml",
        "html" | "xml" => "markup",
        "md" => "markdown",
        "golang" => "go",
        "rs" => "rust",
        other => other,
    }
}

/// Canonical grammar key for a fence language, or `""` if none is known.
pub fn normalize_lang(lang: &str) -> String {
    let key = alias(lang);
    if !key.is_empty() && PRISM_KEYS.contains(&key) { key.to_owned() } else { String::new() }
}

/// The syntect token for a grammar key.
pub fn syntect_token(key: &str) -> &str {
    match key {
        "markup" | "html" | "mathml" | "ssml" => "html",
        "svg" | "xml" | "atom" | "rss" => "xml",
        "javascript" | "js" => "js",
        "typescript" | "ts" => "ts",
        "jsx" => "jsx",
        "tsx" => "tsx",
        "json" | "webmanifest" => "json",
        "bash" | "sh" | "shell" => "sh",
        "python" | "py" => "py",
        "yaml" | "yml" => "yaml",
        "go" => "go",
        "rust" => "rs",
        "markdown" | "md" => "md",
        "clike" => "c",
        other => other,
    }
}

fn re(p: &str) -> Regex {
    Regex::new(p).unwrap()
}

type Test = Box<dyn Fn(&str, &[&str]) -> bool + Send + Sync>;

/// Ordered most-specific to least; first match wins.
static RULES: LazyLock<Vec<(&'static str, Test)>> = LazyLock::new(|| {
    let diff_line = [re(r"^[+-] "), re(r"^@@ .* @@"), re(r"^diff --git")];
    let py = [re(r"(?m)^\s*(def|class)\s+\w+\s*[(:]"), re(r"(?m)^\s*(from\s+[\w.]+\s+)?import\s+\w+"), re(r"(?m)^\s*(if|elif|for|while|with)\b.*:\s*$")];
    let py_print = (re(r"\bprint\("), re(r"(?m):\s*$"));
    let rust_fn = re(r"\bfn\s+\w+\s*\(");
    let rust_any = [re(r"\blet\s+mut\b"), re(r"->\s*\w+"), re(r"\bimpl\b"), re(r"println!"), re(r"::")];
    let go_pkg = re(r"(?m)^\s*package\s+\w+");
    let go_func = re(r"\bfunc\s+\w*\s*\(");
    let go_any = [re(r":="), re(r"\bfmt\."), re(r"\bimport\s+\(")];
    let sql_a = re(r"(?i)\b(SELECT|INSERT\s+INTO|UPDATE|DELETE\s+FROM|CREATE\s+(TABLE|INDEX|VIEW)|ALTER\s+TABLE|DROP\s+TABLE)\b");
    let sql_b = re(r"(?i)\b(FROM|WHERE|VALUES|SET|JOIN)\b");
    let mk_doctype = re(r"(?i)^\s*<!doctype html>");
    let mk_tag = re(r"(?i)^\s*<(html|head|body|div|span|p|a|ul|li|table|svg|section|main|header|footer)\b");
    let mk_close = re(r"(?i)</[a-z][\w-]*>");
    let mk_open = re(r"(?i)<[a-z][\w-]*[\s>]");
    let ts_ann = re(r":\s*(string|number|boolean|void|any|unknown|never|[A-Z]\w*)\b");
    let tsx_tag = re(r"<[A-Z]\w*[\s/>]");
    let jsx = [re(r"\breturn\s*\("), re(r"<[A-Za-z][\w-]*[\s/>]"), re(r"(=>|\bfunction\b)")];
    let ts = [
        re(r"\b(interface|enum|namespace)\s+\w+"),
        re(r"\btype\s+\w+\s*="),
        re(r":\s*(string|number|boolean|void|any|unknown|never|Promise<|Record<|Array<)"),
        re(r"\b(public|private|protected|readonly)\s+\w+"),
        re(r"\bas\s+(const|\w+)\b"),
    ];
    let bash = [
        re(r"(?m)^#!.*\b(ba|z)?sh\b"),
        re(r"(?m)^\s*(export|sudo|cd|echo|cat|grep|sed|awk|curl|chmod|mkdir|rm|cp|mv)\s+"),
        re(r"(?m)^\s*(npm|bun|yarn|pnpm|git|docker|kubectl|brew)\s+\w+"),
    ];
    let bash_var = (re(r"\$\{?\w+\}?"), re(r"\b(then|fi|done|esac)\b"));
    let css = re(r"[.#]?[\w-]+\s*\{[^}]*:[^}]*;[^}]*\}");
    let js = [re(r"\b(const|let|var)\s+\w+\s*="), re(r"\bfunction\b"), re(r"=>"), re(r"\b(import|export)\b.*\bfrom\b"), re(r"\b(require|module\.exports)\b")];
    let yaml_doc = re(r"^---\s*$");
    let yaml_kv = re(r"^\s*[\w.-]+:\s*(.+)?$");

    let any = |rs: &[Regex], t: &str| rs.iter().any(|r| r.is_match(t));
    vec![
        (
            "diff",
            Box::new(move |_: &str, lines: &[&str]| lines.len() > 1 && lines.iter().filter(|l| diff_line.iter().any(|r| r.is_match(l))).count() >= 2) as Test,
        ),
        ("python", Box::new(move |t: &str, _: &[&str]| any(&py, t) || (py_print.0.is_match(t) && py_print.1.is_match(t)))),
        ("rust", Box::new(move |t: &str, _: &[&str]| rust_fn.is_match(t) && any(&rust_any, t))),
        ("go", Box::new(move |t: &str, _: &[&str]| go_pkg.is_match(t) || (go_func.is_match(t) && any(&go_any, t)))),
        ("sql", Box::new(move |t: &str, _: &[&str]| sql_a.is_match(t) && sql_b.is_match(t))),
        (
            "markup",
            Box::new(move |t: &str, _: &[&str]| mk_doctype.is_match(t) || mk_tag.is_match(t.trim()) || (mk_close.is_match(t) && mk_open.is_match(t))),
        ),
        ("tsx", Box::new(move |t: &str, _: &[&str]| ts_ann.is_match(t) && tsx_tag.is_match(t))),
        ("jsx", Box::new(move |t: &str, _: &[&str]| jsx.iter().all(|r| r.is_match(t)))),
        ("typescript", Box::new(move |t: &str, _: &[&str]| any(&ts, t))),
        ("bash", Box::new(move |t: &str, _: &[&str]| any(&bash, t) || (bash_var.0.is_match(t) && bash_var.1.is_match(t)))),
        ("css", Box::new(move |t: &str, _: &[&str]| css.is_match(&t.replace('\n', " ")))),
        ("javascript", Box::new(move |t: &str, _: &[&str]| any(&js, t))),
        (
            "yaml",
            Box::new(move |_: &str, lines: &[&str]| {
                if lines.iter().any(|l| yaml_doc.is_match(l)) {
                    return true;
                }
                let kv = lines.iter().filter(|l| yaml_kv.is_match(l) && !l.trim().ends_with('{')).count();
                let non_empty = lines.iter().filter(|l| !l.trim().is_empty()).count();
                kv >= 2 && kv as f64 / non_empty as f64 > 0.6
            }),
        ),
    ]
});

/// Best-guess grammar key for a snippet, or `""`.
pub fn detect_language(code: &str) -> &'static str {
    let t = code.trim();
    if t.is_empty() {
        return "";
    }
    if (t.starts_with('{') || t.starts_with('[')) && serde_json::from_str::<serde_json::Value>(t).is_ok() {
        return "json";
    }
    let lines: Vec<&str> = code.split('\n').collect();
    RULES.iter().find(|(_, test)| test(code, &lines)).map_or("", |(lang, _)| lang)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_aliases_to_prism_keys() {
        assert_eq!(normalize_lang("ts"), "typescript");
        assert_eq!(normalize_lang("html"), "markup");
        assert_eq!(normalize_lang("svg"), "svg");
        assert_eq!(normalize_lang("c"), "");
        assert_eq!(normalize_lang(""), "");
    }

    #[test]
    fn detects_common_languages() {
        assert_eq!(detect_language("{\"a\": 1}"), "json");
        assert_eq!(detect_language("fn main() {\n    let mut x = 1;\n}"), "rust");
        assert_eq!(detect_language("def f(x):\n    return x"), "python");
        assert_eq!(detect_language("const a = 1;\nconsole.log(a)"), "javascript");
        assert_eq!(detect_language("interface A { b: string }"), "typescript");
        assert_eq!(detect_language("git status\nnpm install"), "bash");
        assert_eq!(detect_language("SELECT * FROM users WHERE id = 1"), "sql");
        assert_eq!(detect_language("- a\n+ b\n+ c"), "diff");
        assert_eq!(detect_language("just some words"), "");
    }
}

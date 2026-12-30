//! Definitions of a source file: functions, types, methods… Found without a compiler, from the text.

use regex::Regex;
use std::ops::Range;
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq)]
pub struct Symbol {
    pub name: String,
    pub kind: &'static str,
    /// Names of the containers and of the symbol: `Type/method`.
    pub path: String,
    /// Bytes, from the beginning of the first line to the end of the last one.
    pub range: Range<usize>,
}

#[derive(Clone, Copy, PartialEq)]
enum Family {
    Braces,
    Python,
    Ruby,
}

fn family(file: &str) -> Option<Family> {
    Some(match file.rsplit('.').next()?.to_lowercase().as_str() {
        "rs" | "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "java" | "kt" | "kts"
        | "cs" | "go" | "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "php" | "swift" | "scala"
        | "dart" => Family::Braces,
        "py" | "pyi" => Family::Python,
        "rb" => Family::Ruby,
        _ => return None,
    })
}

pub fn is_code(file: &str) -> bool {
    family(file).is_some()
}

/// The same text, of the same length, with spaces in place of the comments and of the strings.
pub fn mask(text: &str, file: &str) -> String {
    let family = family(file);
    let hash = family.is_some_and(|f| f != Family::Braces) || file.ends_with(".php");
    let slashes = family == Some(Family::Braces);
    let rust = file.ends_with(".rs");
    let b = text.as_bytes();
    let mut out = b.to_vec();
    let mut i = 0;
    let end_of = |from: usize, what: &[u8]| {
        b[from..]
            .windows(what.len())
            .position(|w| w == what)
            .map_or(b.len(), |p| from + p + what.len())
    };
    while i < b.len() {
        let rest = &b[i..];
        let end = if (slashes && rest.starts_with(b"//")) || (hash && b[i] == b'#') {
            i + rest.iter().position(|c| *c == b'\n').unwrap_or(rest.len())
        } else if slashes && rest.starts_with(b"/*") {
            end_of(i + 2, b"*/")
        } else if rest.starts_with(b"\"\"\"") || rest.starts_with(b"'''") {
            end_of(i + 3, &rest[..3])
        } else if rust && b[i] == b'r' && (i == 0 || !word(b[i - 1])) {
            let n = rest[1..].iter().take_while(|c| **c == b'#').count();
            if rest.get(1 + n) != Some(&b'"') {
                i += 1;
                continue;
            }
            let close = [b"\"".as_slice(), &vec![b'#'; n]].concat();
            end_of(i + 2 + n, &close)
        } else if b[i] == b'\'' && rust && rest.get(1) != Some(&b'\\') && {
            // A lifetime, not a character.
            let c = text[i + 1..].chars().next().map_or(1, char::len_utf8);
            rest.get(1 + c) != Some(&b'\'')
        } {
            i += 1;
            continue;
        } else if matches!(b[i], b'"' | b'\'' | b'`') {
            let quote = b[i];
            let mut j = i + 1;
            while j < b.len() && b[j] != quote && (quote == b'`' || rust || b[j] != b'\n') {
                j += 1 + usize::from(b[j] == b'\\');
            }
            (j + 1).min(b.len())
        } else {
            i += 1;
            continue;
        };
        for c in &mut out[i..end] {
            if *c != b'\n' && *c != b'\r' {
                *c = b' ';
            }
        }
        i = end;
    }
    String::from_utf8(out).unwrap_or_else(|_| text.into())
}

fn word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80
}

static NAMED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[ \t]*(?:(?:pub(?:\([^)]*\))?|export|default|async|unsafe|extern|abstract|final|static|public|private|protected|internal|partial|sealed|open|data|override|inline|virtual|readonly|declare|const|mutating|suspend|case)[ \t]+)*(fn|func|function\*?|fun|def|class|struct|enum|trait|interface|impl|mod|module|namespace|type|union|object|protocol|extension|record)\b(?:[ \t]*<[^{}\n]*?>)?[ \t]*(?:\([^)\n]*\)[ \t]*)?([^\s({;:=,]+)?([^\n]*)").expect("regex")
});
static VALUE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^(?:(?:pub(?:\([^)]*\))?|export|default|declare)[ \t]+)*(const|static|let|var|val)[ \t]+(?:mut[ \t]+)?([\w$]+)").expect("regex")
});
/// Method or function without a keyword: JavaScript, Java, C#, C, C++…
static BARE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[ \t]*((?:[\w$<>\[\],.*&?:~@#]+[ \t]+[*&]*)*)([\w$#~]+(?:::[\w~]+)*)[ \t]*\([^;{}]*\)[^;{}()=]*\{").expect("regex")
});
static PYTHON: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^([ \t]*)(?:async[ \t]+)?(def|class)[ \t]+(\w+)").expect("regex")
});
static RUBY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^([ \t]*)(def|class|module)[ \t]+([\w.:?!]+)").expect("regex")
});

const NOT_NAMES: &[&str] = &[
    "if", "for", "while", "switch", "catch", "return", "function", "match", "else", "do", "try", "synchronized", "using",
    "lock", "foreach", "with", "new", "await", "throw", "loop", "unless", "guard", "fn", "sizeof",
];

fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |p| p + 1)
}

fn line_end(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |p| at + p)
}

/// End of a definition with braces: its closing brace, or its semicolon.
fn block_end(masked: &str, from: usize) -> usize {
    let (mut braces, mut others) = (0i32, 0i32);
    for (i, c) in masked[from..].bytes().enumerate() {
        match c {
            b'{' => braces += 1,
            b'}' => {
                braces -= 1;
                if braces < 0 {
                    return line_start(masked, from + i).max(from);
                }
                if braces == 0 && others <= 0 {
                    return line_end(masked, from + i);
                }
            }
            b'(' | b'[' => others += 1,
            b')' | b']' => others -= 1,
            b';' if braces == 0 && others <= 0 => return line_end(masked, from + i),
            _ => {}
        }
    }
    masked.len()
}

/// End of a definition whose content is further to the right than its first line.
fn indent_end(masked: &str, from: usize, indent: usize, ruby: bool) -> usize {
    let mut end = line_end(masked, from);
    // The parameters may continue on lines that are not further to the right.
    let mut open = 0i32;
    let count = |l: &str| {
        l.bytes().fold(0, |n, c| match c {
            b'(' | b'[' | b'{' => n + 1,
            b')' | b']' | b'}' => n - 1,
            _ => n,
        })
    };
    open += count(&masked[from..end]);
    while end < masked.len() {
        let next = line_end(masked, end + 1);
        let line = &masked[end + 1..next];
        let t = line.trim_start();
        if !t.is_empty() {
            if open <= 0 && line.len() - t.len() <= indent {
                if ruby && t.starts_with("end") {
                    return next;
                }
                break;
            }
            open += count(line);
        }
        end = next;
    }
    let kept = masked[from..end].trim_end().len();
    line_end(masked, from + kept)
}

/// Every definition of a file, in the order of the text.
pub fn symbols(text: &str, file: &str) -> Vec<Symbol> {
    let Some(family) = family(file) else {
        return vec![];
    };
    let masked = mask(text, file);
    let mut found: Vec<(String, &'static str, Range<usize>)> = vec![];
    if family == Family::Braces {
        for c in NAMED.captures_iter(&masked) {
            let (Some(all), Some(word)) = (c.get(0), c.get(1)) else {
                continue;
            };
            let kind = match word.as_str() {
                "fn" | "func" | "function" | "function*" | "fun" | "def" => "function",
                "class" | "record" | "object" => "class",
                "struct" | "union" => "struct",
                "enum" => "enum",
                "trait" | "interface" | "protocol" => "interface",
                "impl" | "extension" => "impl",
                "type" => "type",
                _ => "module",
            };
            let mut name = c.get(2).map_or("", |n| n.as_str()).to_string();
            if kind == "impl" {
                let line = &masked[word.start()..line_end(&masked, word.start())];
                name = line.split('{').next().unwrap_or("").trim().into();
            } else if let Some(p) = name.find('<') {
                name.truncate(p);
            }
            // `type: "x"`, `object.name`: fields and expressions, not definitions.
            let word_like = name.chars().all(|c| c.is_alphanumeric() || "_$#.:*".contains(c));
            if name.is_empty() || (kind != "impl" && !word_like) {
                continue;
            }
            found.push((name, kind, line_start(&masked, word.start())..block_end(&masked, all.start())));
        }
        for c in VALUE.captures_iter(&masked) {
            if let (Some(all), Some(name)) = (c.get(0), c.get(2)) {
                if ["fn", "enum", "class"].contains(&name.as_str()) {
                    continue;
                }
                found.push((name.as_str().into(), "variable", all.start()..block_end(&masked, all.start())));
            }
        }
        for c in BARE.captures_iter(&masked) {
            let (Some(all), Some(name)) = (c.get(0), c.get(2)) else {
                continue;
            };
            let before = c.get(1).map_or("", |b| b.as_str());
            let known = |w: &str| NOT_NAMES.contains(&w);
            let first = line_start(&masked, name.start());
            let taken = found.iter().any(|f| f.2.start == first);
            if taken || known(name.as_str()) || before.split_whitespace().any(known) {
                continue;
            }
            found.push((name.as_str().into(), "method", first..block_end(&masked, all.start())));
        }
    } else {
        let ruby = family == Family::Ruby;
        for c in if ruby { &*RUBY } else { &*PYTHON }.captures_iter(&masked) {
            let (Some(all), Some(indent), Some(word), Some(name)) = (c.get(0), c.get(1), c.get(2), c.get(3)) else {
                continue;
            };
            let kind = match word.as_str() {
                "def" => "function",
                "module" => "module",
                _ => "class",
            };
            let end = indent_end(&masked, all.start(), indent.len(), ruby);
            found.push((name.as_str().into(), kind, all.start()..end));
        }
    }
    found.sort_by_key(|f| (f.2.start, std::cmp::Reverse(f.2.end)));
    let mut open: Vec<(String, usize)> = vec![];
    found
        .into_iter()
        .map(|(name, kind, range)| {
            while open.last().is_some_and(|o| o.1 <= range.start) {
                open.pop();
            }
            let mut path: Vec<&str> = open.iter().map(|o| o.0.as_str()).collect();
            path.push(&name);
            let path = path.join("/");
            open.push((name.clone(), range.end));
            Symbol {
                name,
                kind,
                path,
                range,
            }
        })
        .collect()
}

/// Uses of a name in the code, out of the comments and the strings.
pub fn uses(masked: &str, name: &str) -> Vec<usize> {
    let b = masked.as_bytes();
    masked
        .match_indices(name)
        .map(|(i, _)| i)
        .filter(|&i| (i == 0 || !word(b[i - 1])) && !b.get(i + name.len()).is_some_and(|c| word(*c)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(text: &str, file: &str) -> Vec<String> {
        symbols(text, file).into_iter().map(|s| s.path).collect()
    }

    #[test]
    fn several_languages() {
        let rust = "use a;\npub struct P<'a> { x: &'a str }\n\nimpl<'a> P<'a> {\n    // fn no() {}\n    pub(crate) async fn go(&self) -> String {\n        let s = \"fn no() {\"; let c = '{';\n        if true { s.into() } else { r#\"}\"#.into() }\n    }\n    fn b() {}\n}\nconst N: u8 = 1;\nmod t;\n";
        assert_eq!(
            paths(rust, "a.rs"),
            ["P", "impl<'a> P<'a>", "impl<'a> P<'a>/go", "impl<'a> P<'a>/b", "N", "t"]
        );
        let go = &symbols(rust, "a.rs")[2];
        let body = &rust[go.range.clone()];
        assert!(body.starts_with("    pub(crate)") && body.ends_with("    }"), "{body}");
        let ts = "export class Shop extends A {\n  private items: string[] = [];\n  constructor(x: number) { super(); }\n  async add(i: string): Promise<void> {\n    if (i) { this.items.push(i); }\n  }\n}\nexport const make = (n: number) => {\n  return new Shop(n);\n};\nexport default function main() {}\n";
        assert_eq!(paths(ts, "a.ts"), ["Shop", "Shop/constructor", "Shop/add", "make", "main"]);
        let py = "class A(B):\n    \"\"\"def no(): \"\"\"\n    def f(self,\n    x):\n        return 1\n\n    @property\n    def g(self): return 2\n\ndef main():\n    pass\n";
        assert_eq!(paths(py, "a.py"), ["A", "A/f", "A/g", "main"]);
        let java = "public class C {\n    private final int n;\n    public List<String> all(int a, String b) throws E {\n        for (int i = 0; i < 3; i++) { x(i); }\n        return null;\n    }\n}\n";
        assert_eq!(paths(java, "C.java"), ["C", "C/all"]);
        let go = "type T struct {\n\tn int\n}\n\nfunc (t *T) Get() int {\n\treturn t.n\n}\n";
        assert_eq!(paths(go, "a.go"), ["T", "Get"]);
        let rb = "class A\n  def x\n    1\n  end\nend\n";
        assert_eq!(paths(rb, "a.rb"), ["A", "A/x"]);
        assert_eq!(&rb[symbols(rb, "a.rb")[1].range.clone()], "  def x\n    1\n  end");
    }

    #[test]
    fn uses_are_whole_words_of_the_code() {
        let t = "let ab = a; // a\nb(\"a\", a_b, a)";
        assert_eq!(uses(&mask(t, "x.js"), "a").len(), 2);
    }
}

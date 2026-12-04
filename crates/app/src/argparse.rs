//! Python 3.11's argparse, as far as the CLI uses it: the parsing (abbreviated long options, `--opt=value`, `--`,
//! nargs None/?/*/+, append, store_true, a subcommand), the help text (HelpFormatter: usage wrapping, the help
//! column, textwrap with its hyphen rules) and the error messages with their exit codes, character for character.

use library::py;
use regex::Regex;
use store::pyjson::Json;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Nargs {
    One,
    Opt,
    Star,
    Plus,
    Zero,
    Parser,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Store,
    StoreTrue,
    Append,
    Help,
    Sub,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Ty {
    Str,
    Int,
    Float,
}

#[derive(Clone, Debug)]
pub struct Arg {
    pub opts: Vec<String>,
    pub dest: String,
    pub kind: Kind,
    pub nargs: Nargs,
    pub ty: Ty,
    pub choices: Option<Vec<String>>,
    pub default: Json,
    pub konst: Json,
    pub help: Option<String>,
    pub metavar: Option<String>,
    pub required: bool,
}

impl Arg {
    /// A positional (`add_argument("name")`): required unless nargs is ? or *.
    pub fn pos(dest: &str) -> Arg {
        Arg { opts: vec![], dest: dest.into(), kind: Kind::Store, nargs: Nargs::One, ty: Ty::Str, choices: None,
              default: Json::Null, konst: Json::Null, help: None, metavar: None, required: true }
    }
    /// An option (`add_argument("--name", ...)`), dest given as argparse derives it.
    pub fn opt(opts: &[&str], dest: &str) -> Arg {
        Arg { opts: opts.iter().map(|s| s.to_string()).collect(), required: false, ..Arg::pos(dest) }
    }
    pub fn flag(opts: &[&str], dest: &str) -> Arg {
        Arg { kind: Kind::StoreTrue, nargs: Nargs::Zero, default: Json::Bool(false), konst: Json::Bool(true), ..Arg::opt(opts, dest) }
    }
    pub fn append(mut self) -> Arg {
        self.kind = Kind::Append;
        self
    }
    pub fn nargs(mut self, n: Nargs) -> Arg {
        self.nargs = n;
        if self.opts.is_empty() {
            self.required = !matches!(n, Nargs::Opt | Nargs::Star);
        }
        self
    }
    pub fn ty(mut self, t: Ty) -> Arg {
        self.ty = t;
        self
    }
    pub fn choices(mut self, c: &[&str]) -> Arg {
        self.choices = Some(c.iter().map(|s| s.to_string()).collect());
        self
    }
    pub fn default(mut self, v: Json) -> Arg {
        self.default = v;
        self
    }
    pub fn konst(mut self, v: Json) -> Arg {
        self.konst = v;
        self
    }
    pub fn help(mut self, h: &str) -> Arg {
        self.help = Some(h.into());
        self
    }
    pub fn metavar(mut self, m: &str) -> Arg {
        self.metavar = Some(m.into());
        self
    }
    pub fn required(mut self) -> Arg {
        self.required = true;
        self
    }
}

pub struct Sub {
    pub name: String,
    /// None: not listed under the subcommand line in -h (argparse's add_parser without help=)
    pub help: Option<String>,
    pub parser: Parser,
}

pub struct Parser {
    pub prog: String,
    pub description: Option<String>,
    pub args: Vec<Arg>,
    pub subs: Vec<Sub>,
}

/// How a parse ends early: help on stdout (exit 0) or an error on stderr (exit 2).
#[derive(Debug, PartialEq)]
pub enum Exit {
    Help(String),
    Error(String),
}

/// The parsed values, in the order argparse sets them (a Namespace).
pub type Namespace = Vec<(String, Json)>;

fn ns_set(ns: &mut Namespace, k: &str, v: Json) {
    match ns.iter_mut().find(|(n, _)| n == k) {
        Some(e) => e.1 = v,
        None => ns.push((k.into(), v)),
    }
}

enum PErr {
    Arg(String, String),
    Plain(String),
    Exit(Exit),
}

fn arg_name(a: &Arg) -> String {
    if !a.opts.is_empty() {
        a.opts.join("/")
    } else if let Some(m) = &a.metavar {
        m.clone()
    } else {
        a.dest.clone()
    }
}

/// Python's repr() of a str (tags::util::py_repr_str: Python 3.11's printable table).
pub fn py_repr(s: &str) -> String {
    tags::util::py_repr_str(s)
}


// ---------------------------------------------------------------------------------------------------------------
// textwrap.wrap (break_on_hyphens, break_long_words, drop_whitespace)
// ---------------------------------------------------------------------------------------------------------------

fn tw_ws(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\x0b' | '\x0c' | '\r' | ' ')
}
fn tw_wp(c: char) -> bool {
    py::is_word(c) || "!\"'&.,?".contains(c)
}
fn tw_lt(c: char) -> bool {
    py::is_word(c) && py::decimal(c).is_none()
}

/// textwrap's wordsep_re split: whitespace runs, words, and words broken after hyphens.
fn tw_chunks(s: &[char]) -> Vec<String> {
    let n = s.len();
    let at = |i: isize| -> Option<char> { if i >= 0 && (i as usize) < n { Some(s[i as usize]) } else { None } };
    let is = |i: isize, f: &dyn Fn(char) -> bool| at(i).is_some_and(f);
    // -{2,} then \w at i
    let dashes_word = |i: usize| -> bool {
        let mut j = i;
        while j < n && s[j] == '-' {
            j += 1;
        }
        j - i >= 2 && j < n && py::is_word(s[j])
    };
    let mut out = vec![];
    let mut p = 0;
    while p < n {
        if tw_ws(s[p]) {
            let mut e = p;
            while e < n && tw_ws(s[e]) {
                e += 1;
            }
            out.push(s[p..e].iter().collect());
            p = e;
            continue;
        }
        if p > 0 && tw_wp(s[p - 1]) && dashes_word(p) {
            let mut e = p;
            while s[e] == '-' {
                e += 1;
            }
            out.push(s[p..e].iter().collect());
            p = e;
            continue;
        }
        let mut end = n;
        let mut e = p + 1;
        while e <= n {
            let ei = e as isize;
            // hyphenated word: '-' at e, (?<=lt{2}-) or (?<=lt-lt-), then (?=lt -? lt)
            if e < n && s[e] == '-' && !tw_ws(s[e - 1]) {
                let behind = (is(ei - 2, &tw_lt) && is(ei - 1, &tw_lt))
                    || (is(ei - 3, &tw_lt) && at(ei - 2) == Some('-') && is(ei - 1, &tw_lt));
                let ahead = is(ei + 1, &tw_lt) && (is(ei + 2, &tw_lt) || (at(ei + 2) == Some('-') && is(ei + 3, &tw_lt)));
                if behind && ahead {
                    end = e + 1;
                    break;
                }
            }
            if e == n || tw_ws(s[e]) {
                end = e;
                break;
            }
            if tw_wp(s[e - 1]) && dashes_word(e) {
                end = e;
                break;
            }
            e += 1;
        }
        out.push(s[p..end].iter().collect());
        p = end;
    }
    out
}

pub fn tw_wrap(text: &str, width: usize, indent: &str) -> Vec<String> {
    let s: Vec<char> = text.chars().map(|c| if tw_ws(c) { ' ' } else { c }).collect();
    let mut chunks: Vec<Vec<char>> = tw_chunks(&s).into_iter().map(|c| c.chars().collect()).collect();
    chunks.reverse();
    let blank = |c: &Vec<char>| c.iter().all(|&ch| py::is_space(ch));
    let mut lines: Vec<String> = vec![];
    let ilen = indent.chars().count();
    while !chunks.is_empty() {
        let mut cur: Vec<Vec<char>> = vec![];
        let mut cur_len = 0usize;
        let w = width as isize - ilen as isize;
        if !lines.is_empty() && blank(chunks.last().unwrap()) {
            chunks.pop();
        }
        while let Some(c) = chunks.last() {
            if (cur_len + c.len()) as isize <= w {
                cur_len += c.len();
                cur.push(chunks.pop().unwrap());
            } else {
                break;
            }
        }
        if let Some(c) = chunks.last() {
            if c.len() as isize > w {
                let space_left = if w < 1 { 1 } else { (w as usize).saturating_sub(cur_len) };
                let chunk = chunks.pop().unwrap();
                let mut end = space_left.min(chunk.len());
                if chunk.len() > space_left {
                    if let Some(h) = chunk[..space_left.min(chunk.len())].iter().rposition(|&c| c == '-') {
                        if h > 0 && chunk[..h].iter().any(|&c| c != '-') {
                            end = h + 1;
                        }
                    }
                }
                cur.push(chunk[..end].to_vec());
                let rest = chunk[end..].to_vec();
                chunks.push(rest);
                if chunks.last().is_some_and(|c| c.is_empty()) {
                    // Python keeps an empty chunk; it adds nothing and is dropped by the next line's loop
                }
            }
        }
        if cur.last().is_some_and(&blank) {
            cur.pop();
        }
        if !cur.is_empty() {
            let mut l = indent.to_string();
            for c in &cur {
                l.extend(c.iter());
            }
            lines.push(l);
        }
    }
    lines
}

fn collapse(text: &str) -> String {
    let mut o = String::new();
    let mut sp = false;
    for c in text.chars() {
        if matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c') {
            if !sp {
                o.push(' ');
            }
            sp = true;
        } else {
            o.push(c);
            sp = false;
        }
    }
    o.trim_matches(py::is_space).to_string()
}

fn clen(s: &str) -> usize {
    s.chars().count()
}

/// shutil.get_terminal_size().columns: COLUMNS, else the terminal on stdout, else 80
pub fn columns() -> i64 {
    let env = std::env::var("COLUMNS").ok().and_then(|v| py::int(&v)).unwrap_or(0);
    if env > 0 {
        return env as i64;
    }
    #[cfg(unix)]
    {
        let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
        if unsafe { libc::ioctl(1, libc::TIOCGWINSZ, &mut ws) } == 0 && ws.ws_col > 0 {
            return ws.ws_col as i64;
        }
    }
    80
}

// ---------------------------------------------------------------------------------------------------------------
// HelpFormatter
// ---------------------------------------------------------------------------------------------------------------

struct Fmt {
    width: i64,
    max_pos: i64,
    action_max: i64,
}

impl Parser {
    pub fn new(prog: &str, description: Option<&str>) -> Parser {
        let help = Arg { kind: Kind::Help, nargs: Nargs::Zero, default: Json::Null, help: Some("show this help message and exit".into()),
                         ..Arg::opt(&["-h", "--help"], "help") };
        Parser { prog: prog.into(), description: description.map(Into::into), args: vec![help], subs: vec![] }
    }

    pub fn add(&mut self, a: Arg) {
        self.args.push(a);
    }

    /// add_subparsers(dest=...): the positional that takes the subcommand.
    pub fn subparsers(&mut self, dest: &str) {
        let mut a = Arg::pos(dest).nargs(Nargs::Parser);
        a.kind = Kind::Sub;
        a.required = false;
        a.choices = Some(vec![]);
        self.args.push(a);
    }

    /// add_parser: prog is "<this prog> <name>" unless given.
    pub fn add_parser(&mut self, name: &str, help: Option<&str>, prog: Option<&str>, description: Option<&str>) -> &mut Parser {
        let prog = prog.map(String::from).unwrap_or_else(|| format!("{} {}", self.prog, name));
        if let Some(a) = self.args.iter_mut().find(|a| a.kind == Kind::Sub) {
            a.choices.as_mut().unwrap().push(name.into());
        }
        self.subs.push(Sub { name: name.into(), help: help.map(Into::into), parser: Parser::new(&prog, description) });
        &mut self.subs.last_mut().unwrap().parser
    }

    pub fn sub(&self, name: &str) -> Option<&Parser> {
        self.subs.iter().find(|s| s.name == name).map(|s| &s.parser)
    }

    fn pseudo(&self, a: &Arg) -> Vec<Arg> {
        if a.kind != Kind::Sub {
            return vec![];
        }
        self.subs.iter().filter_map(|s| s.help.as_ref().map(|h| Arg::pos(&s.name).metavar(&s.name).help(h))).collect()
    }

    fn fmt(&self) -> Fmt {
        let width = columns() - 2;
        Fmt { width, max_pos: 24.min((width - 20).max(4)), action_max: 0 }
    }

    pub fn format_usage(&self) -> String {
        let f = self.fmt();
        format!("{}\n", self.usage(&f).trim_matches('\n'))
    }

    pub fn format_help(&self) -> String {
        let mut f = self.fmt();
        for a in &self.args {
            let mut l = clen(&invocation(a));
            for s in self.pseudo(a) {
                l = l.max(clen(&invocation(&s)));
            }
            f.action_max = f.action_max.max(l as i64 + 2);
        }
        let mut parts = String::new();
        parts.push_str(&self.usage(&f));
        if let Some(d) = &self.description {
            let w = f.width.max(11) as usize;
            parts.push_str(&tw_wrap(&collapse(d), w, "").join("\n"));
            parts.push_str("\n\n");
        }
        for (title, positional) in [("positional arguments", true), ("options", false)] {
            let mut items = String::new();
            for a in self.args.iter().filter(|a| a.opts.is_empty() == positional) {
                items.push_str(&self.format_action(&f, a, 2));
            }
            if !items.is_empty() {
                parts.push_str(&format!("\n{title}:\n{items}\n"));
            }
        }
        let mut s = format!("\n{parts}\n");
        let re = Regex::new(r"\n\n\n+").unwrap();
        s = re.replace_all(&s, "\n\n").into_owned();
        format!("{}\n", s.trim_matches('\n'))
    }

    fn format_action(&self, f: &Fmt, a: &Arg, indent: i64) -> String {
        let help_pos = (f.action_max + 2).min(f.max_pos);
        let help_width = (f.width - help_pos).max(11);
        let action_width = help_pos - indent - 2;
        let header = invocation(a);
        let pad = |n: i64| " ".repeat(n.max(0) as usize);
        let help = a.help.clone().filter(|h| !h.is_empty());
        let mut out = String::new();
        let mut indent_first = 0;
        let mut ended = false;
        if help.is_none() {
            out.push_str(&format!("{}{}\n", pad(indent), header));
            ended = true;
        } else if clen(&header) as i64 <= action_width {
            out.push_str(&format!("{}{}{}  ", pad(indent), header, pad(action_width - clen(&header) as i64)));
        } else {
            out.push_str(&format!("{}{}\n", pad(indent), header));
            indent_first = help_pos;
            ended = true;
        }
        match help {
            Some(h) if !h.trim_matches(py::is_space).is_empty() => {
                let text = h.replace("%%", "%");
                let lines = tw_wrap(&collapse(&text), help_width as usize, "");
                for (i, l) in lines.iter().enumerate() {
                    out.push_str(&format!("{}{}\n", pad(if i == 0 { indent_first } else { help_pos }), l));
                }
            }
            _ if !ended => out.push('\n'),
            _ => {}
        }
        for s in self.pseudo(a) {
            out.push_str(&self.format_action(f, &s, indent + 2));
        }
        out
    }

    fn usage(&self, f: &Fmt) -> String {
        let prefix = "usage: ";
        let prog = &self.prog;
        let opts: Vec<&Arg> = self.args.iter().filter(|a| !a.opts.is_empty()).collect();
        let poss: Vec<&Arg> = self.args.iter().filter(|a| a.opts.is_empty()).collect();
        let all: Vec<&Arg> = opts.iter().chain(poss.iter()).copied().collect();
        let action_usage = actions_usage(&all);
        let usage = [prog.clone(), action_usage].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
        let text_width = f.width;
        if (clen(prefix) + clen(&usage)) as i64 <= text_width {
            return format!("{prefix}{usage}\n\n");
        }
        let opt_parts = usage_parts(&actions_usage(&opts));
        let pos_parts = usage_parts(&actions_usage(&poss));
        let get_lines = |parts: &[String], indent: &str, prefix: Option<&str>| -> Vec<String> {
            let mut lines = vec![];
            let mut line: Vec<String> = vec![];
            let il = clen(indent) as i64;
            let mut line_len = match prefix { Some(p) => clen(p) as i64 - 1, None => il - 1 };
            for part in parts {
                if line_len + 1 + clen(part) as i64 > text_width && !line.is_empty() {
                    lines.push(format!("{indent}{}", line.join(" ")));
                    line.clear();
                    line_len = il - 1;
                }
                line.push(part.clone());
                line_len += clen(part) as i64 + 1;
            }
            if !line.is_empty() {
                lines.push(format!("{indent}{}", line.join(" ")));
            }
            if prefix.is_some() && !lines.is_empty() {
                lines[0] = lines[0].chars().skip(clen(indent)).collect();
            }
            lines
        };
        let lines: Vec<String> = if (clen(prefix) + clen(prog)) as f64 <= 0.75 * text_width as f64 {
            let indent = " ".repeat(clen(prefix) + clen(prog) + 1);
            let mut first = vec![prog.clone()];
            if !opt_parts.is_empty() {
                first.extend(opt_parts.iter().cloned());
                let mut l = get_lines(&first, &indent, Some(prefix));
                l.extend(get_lines(&pos_parts, &indent, None));
                l
            } else if !pos_parts.is_empty() {
                first.extend(pos_parts.iter().cloned());
                get_lines(&first, &indent, Some(prefix))
            } else {
                vec![prog.clone()]
            }
        } else {
            let indent = " ".repeat(clen(prefix));
            let parts: Vec<String> = opt_parts.iter().chain(pos_parts.iter()).cloned().collect();
            let mut l = get_lines(&parts, &indent, None);
            if l.len() > 1 {
                l = get_lines(&opt_parts, &indent, None);
                l.extend(get_lines(&pos_parts, &indent, None));
            }
            let mut v = vec![prog.clone()];
            v.extend(l);
            v
        };
        format!("{prefix}{}\n\n", lines.join("\n"))
    }
}

fn metavar(a: &Arg, default: &str) -> String {
    if let Some(m) = &a.metavar {
        m.clone()
    } else if let Some(c) = &a.choices {
        format!("{{{}}}", c.join(","))
    } else {
        default.to_string()
    }
}

fn format_args(a: &Arg, default: &str) -> String {
    let m = metavar(a, default);
    match a.nargs {
        Nargs::One => m,
        Nargs::Opt => format!("[{m}]"),
        Nargs::Star => format!("[{m} ...]"),
        Nargs::Plus => format!("{m} [{m} ...]"),
        Nargs::Parser => format!("{m} ..."),
        Nargs::Zero => String::new(),
    }
}

fn invocation(a: &Arg) -> String {
    if a.opts.is_empty() {
        return metavar(a, &a.dest);
    }
    if a.nargs == Nargs::Zero {
        return a.opts.join(", ");
    }
    let args = format_args(a, &a.dest.to_uppercase());
    a.opts.iter().map(|o| format!("{o} {args}")).collect::<Vec<_>>().join(", ")
}

fn actions_usage(actions: &[&Arg]) -> String {
    let mut parts = vec![];
    for a in actions {
        if a.opts.is_empty() {
            parts.push(format_args(a, &a.dest));
        } else {
            let mut part = if a.nargs == Nargs::Zero {
                a.opts[0].clone()
            } else {
                format!("{} {}", a.opts[0], format_args(a, &a.dest.to_uppercase()))
            };
            if !a.required {
                part = format!("[{part}]");
            }
            parts.push(part);
        }
    }
    let text = parts.join(" ");
    let text = Regex::new(r"([\[(]) ").unwrap().replace_all(&text, "$1").into_owned();
    let text = Regex::new(r" ([\])])").unwrap().replace_all(&text, "$1").into_owned();
    let text = Regex::new(r"[\[(] *[\])]").unwrap().replace_all(&text, "").into_owned();
    text.trim_matches(py::is_space).to_string()
}

/// re.findall(r'\(.*?\)+(?=\s|$)|\[.*?\]+(?=\s|$)|\S+', text)
fn usage_parts(text: &str) -> Vec<String> {
    let s: Vec<char> = text.chars().collect();
    let n = s.len();
    let ws = |c: char| py::is_space(c);
    let mut out = vec![];
    let mut i = 0;
    while i < n {
        if ws(s[i]) {
            i += 1;
            continue;
        }
        let mut end = None;
        for (open, close) in [('(', ')'), ('[', ']')] {
            if s[i] != open {
                continue;
            }
            let mut j = i + 1;
            while j < n && s[j] != '\n' {
                if s[j] == close {
                    let mut k = j;
                    while k < n && s[k] == close {
                        k += 1;
                    }
                    if k == n || ws(s[k]) {
                        end = Some(k);
                        break;
                    }
                }
                j += 1;
            }
            if end.is_some() {
                break;
            }
        }
        let e = end.unwrap_or_else(|| {
            let mut k = i;
            while k < n && !ws(s[k]) {
                k += 1;
            }
            k
        });
        out.push(s[i..e].iter().collect());
        i = e;
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------------------------------------------

#[derive(Clone)]
struct OptTuple {
    action: Option<usize>,
    option: String,
    explicit: Option<String>,
    /// an '=' came between the option and its argument
    sep: bool,
}

fn nargs_pattern(n: Nargs, optional: bool) -> &'static str {
    match (n, optional) {
        (Nargs::One, false) => "(-*A-*)",
        (Nargs::Opt, false) => "(-*A?-*)",
        (Nargs::Star, false) => "(-*[A-]*)",
        (Nargs::Plus, false) => "(-*A[A-]*)",
        (Nargs::Parser, false) => "(-*A[-AO]*)",
        (Nargs::Zero, false) => "(-*-*)",
        (Nargs::One, true) => "(A)",
        (Nargs::Opt, true) => "(A?)",
        (Nargs::Star, true) => "([A]*)",
        (Nargs::Plus, true) => "(A[A]*)",
        (Nargs::Parser, true) => "(A[AO]*)",
        (Nargs::Zero, true) => "()",
    }
}

impl Parser {
    fn option_actions(&self) -> Vec<(String, usize)> {
        let mut v = vec![];
        for (i, a) in self.args.iter().enumerate() {
            for o in &a.opts {
                v.push((o.clone(), i));
            }
        }
        v
    }

    fn parse_optional(&self, s: &str) -> Result<Option<OptTuple>, PErr> {
        let map = self.option_actions();
        let find = |o: &str| map.iter().find(|(k, _)| k == o).map(|(_, i)| *i);
        let mut cs = s.chars();
        let Some(c0) = cs.next() else { return Ok(None) };
        if c0 != '-' {
            return Ok(None);
        }
        if let Some(i) = find(s) {
            return Ok(Some(OptTuple { action: Some(i), option: s.into(), explicit: None, sep: false }));
        }
        if clen(s) == 1 {
            return Ok(None);
        }
        if let Some((o, e)) = s.split_once('=') {
            if let Some(i) = find(o) {
                return Ok(Some(OptTuple { action: Some(i), option: o.into(), explicit: Some(e.into()), sep: true }));
            }
        }
        let c1 = s.chars().nth(1).unwrap();
        let mut tuples = vec![];
        if c1 == '-' {
            let (prefix, explicit, sep) = match s.split_once('=') {
                Some((p, e)) => (p, Some(e.to_string()), true),
                None => (s, None, false),
            };
            for (o, i) in &map {
                if o.starts_with(prefix) {
                    tuples.push(OptTuple { action: Some(*i), option: o.clone(), explicit: explicit.clone(), sep: sep });
                }
            }
        } else {
            let short: String = s.chars().take(2).collect();
            let short_explicit: String = s.chars().skip(2).collect();
            for (o, i) in &map {
                if *o == short {
                    tuples.push(OptTuple { action: Some(*i), option: o.clone(), explicit: Some(short_explicit.clone()), sep: false });
                } else if o.starts_with(s) {
                    tuples.push(OptTuple { action: Some(*i), option: o.clone(), explicit: None, sep: false });
                }
            }
        }
        if tuples.len() > 1 {
            let m: Vec<String> = tuples.iter().map(|t| t.option.clone()).collect();
            return Err(PErr::Plain(format!("ambiguous option: {} could match {}", s, m.join(", "))));
        }
        if let Some(t) = tuples.pop() {
            return Ok(Some(t));
        }
        if Regex::new(r"^-\d+$|^-\d*\.\d+$").unwrap().is_match(s) {
            return Ok(None); // no option looks like a negative number
        }
        if s.contains(' ') {
            return Ok(None);
        }
        Ok(Some(OptTuple { action: None, option: s.into(), explicit: None, sep: false }))
    }

    fn error(&self, msg: &str) -> Exit {
        Exit::Error(format!("{}{}: error: {}\n", self.format_usage(), self.prog, msg))
    }

    /// parse_args: the namespace, or how it ends (help, an error).
    pub fn parse_args(&self, args: &[String]) -> Result<Namespace, Exit> {
        let mut ns = vec![];
        let extras = self.parse_known(args, &mut ns)?;
        if !extras.is_empty() {
            return Err(self.error(&format!("unrecognized arguments: {}", extras.join(" "))));
        }
        Ok(ns)
    }

    fn parse_known(&self, args: &[String], ns: &mut Namespace) -> Result<Vec<String>, Exit> {
        for a in &self.args {
            if a.kind != Kind::Help && !ns.iter().any(|(k, _)| *k == a.dest) {
                ns.push((a.dest.clone(), a.default.clone()));
            }
        }
        let mut unrec = vec![];
        match self.parse_inner(args, ns, &mut unrec) {
            Ok(mut extras) => {
                extras.extend(unrec);
                Ok(extras)
            }
            Err(PErr::Exit(e)) => Err(e),
            Err(PErr::Plain(m)) => Err(self.error(&m)),
            Err(PErr::Arg(n, m)) => Err(self.error(&format!("argument {n}: {m}"))),
        }
    }

    fn get_value(&self, a: &Arg, s: &str) -> Result<Json, PErr> {
        let bad = |t: &str| PErr::Arg(arg_name(a), format!("invalid {t} value: {}", py_repr(s)));
        Ok(match a.ty {
            Ty::Str => Json::Str(s.into()),
            Ty::Int => Json::Int(py::int(s).ok_or_else(|| bad("int"))?.clamp(i64::MIN as i128, i64::MAX as i128) as i64),
            Ty::Float => Json::Float(py::float(s).ok_or_else(|| bad("float"))?),
        })
    }

    fn check_value(&self, a: &Arg, v: &Json) -> Result<(), PErr> {
        if let (Some(c), Json::Str(s)) = (&a.choices, v) {
            if !c.contains(s) {
                let cs: Vec<String> = c.iter().map(|x| py_repr(x)).collect();
                return Err(PErr::Arg(arg_name(a), format!("invalid choice: {} (choose from {})", py_repr(s), cs.join(", "))));
            }
        }
        Ok(())
    }

    fn get_values(&self, a: &Arg, strings: &[String]) -> Result<Json, PErr> {
        let mut st: Vec<String> = strings.to_vec();
        if a.opts.is_empty() && a.nargs != Nargs::Parser {
            if let Some(i) = st.iter().position(|s| s == "--") {
                st.remove(i);
            }
        }
        if st.is_empty() && a.nargs == Nargs::Opt {
            let v = if a.opts.is_empty() { a.default.clone() } else { a.konst.clone() };
            if let Json::Str(s) = &v {
                let v = self.get_value(a, s)?;
                self.check_value(a, &v)?;
                return Ok(v);
            }
            return Ok(v);
        }
        if st.is_empty() && a.nargs == Nargs::Star && a.opts.is_empty() {
            return Ok(if a.default != Json::Null { a.default.clone() } else { Json::List(vec![]) });
        }
        if st.len() == 1 && matches!(a.nargs, Nargs::One | Nargs::Opt) {
            let v = self.get_value(a, &st[0])?;
            self.check_value(a, &v)?;
            return Ok(v);
        }
        if a.nargs == Nargs::Zero {
            return Ok(Json::List(vec![]));
        }
        let mut vals = vec![];
        for s in &st {
            vals.push(self.get_value(a, s)?);
        }
        if a.nargs == Nargs::Parser {
            self.check_value(a, &vals[0])?;
        } else {
            for v in &vals {
                self.check_value(a, v)?;
            }
        }
        Ok(Json::List(vals))
    }

    fn take_action(&self, ai: usize, strings: &[String], ns: &mut Namespace, unrec: &mut Vec<String>) -> Result<(), PErr> {
        let a = &self.args[ai];
        let v = self.get_values(a, strings)?;
        match a.kind {
            Kind::Store => ns_set(ns, &a.dest, v),
            Kind::StoreTrue => ns_set(ns, &a.dest, Json::Bool(true)),
            Kind::Append => {
                let mut items = match ns.iter().find(|(k, _)| *k == a.dest) {
                    Some((_, Json::List(l))) => l.clone(),
                    _ => vec![],
                };
                items.push(v);
                ns_set(ns, &a.dest, Json::List(items));
            }
            Kind::Help => return Err(PErr::Exit(Exit::Help(self.format_help()))),
            Kind::Sub => {
                let Json::List(vals) = v else { unreachable!() };
                let Json::Str(name) = &vals[0] else { unreachable!() };
                ns_set(ns, &a.dest, Json::Str(name.clone()));
                let sub = self.sub(name).unwrap();
                let mut subns = vec![];
                let rest: Vec<String> = strings[1..].to_vec();
                let extras = sub.parse_known(&rest, &mut subns).map_err(PErr::Exit)?;
                for (k, v) in subns {
                    ns_set(ns, &k, v);
                }
                unrec.extend(extras);
            }
        }
        Ok(())
    }

    fn match_partial(&self, positionals: &[usize], pattern: &str) -> Vec<usize> {
        for i in (1..=positionals.len()).rev() {
            let pat: String = positionals[..i].iter().map(|&p| nargs_pattern(self.args[p].nargs, false)).collect();
            let re = Regex::new(&format!("^{pat}")).unwrap();
            if let Some(c) = re.captures(pattern) {
                return (1..=i).map(|g| c.get(g).map_or(0, |m| m.len())).collect();
            }
        }
        vec![]
    }

    fn parse_inner(&self, args: &[String], ns: &mut Namespace, unrec: &mut Vec<String>) -> Result<Vec<String>, PErr> {
        let mut idx: Vec<Option<OptTuple>> = vec![None; args.len()];
        let mut pattern = String::new();
        let mut after = false;
        for (i, s) in args.iter().enumerate() {
            if after {
                pattern.push('A');
            } else if s == "--" {
                pattern.push('-');
                after = true;
            } else if let Some(t) = self.parse_optional(s)? {
                idx[i] = Some(t);
                pattern.push('O');
            } else {
                pattern.push('A');
            }
        }
        let mut positionals: Vec<usize> = (0..self.args.len()).filter(|&i| self.args[i].opts.is_empty()).collect();
        let mut seen: Vec<usize> = vec![];
        let mut extras: Vec<String> = vec![];
        let opt_idx: Vec<usize> = (0..args.len()).filter(|&i| idx[i].is_some()).collect();
        let max_opt = opt_idx.last().map_or(-1, |&i| i as isize);
        let mut start = 0usize;

        macro_rules! consume_positionals {
            ($start:expr) => {{
                let st: usize = $start;
                let counts = self.match_partial(&positionals, &pattern[st..]);
                let mut s = st;
                for (k, &c) in counts.iter().enumerate() {
                    let ai = positionals[k];
                    seen.push(ai);
                    self.take_action(ai, &args[s..s + c], ns, unrec)?;
                    s += c;
                }
                positionals.drain(..counts.len());
                s
            }};
        }

        while (start as isize) <= max_opt {
            let next = *opt_idx.iter().find(|&&i| i >= start).unwrap();
            if start != next {
                let end = consume_positionals!(start);
                if end > start {
                    start = end;
                    continue;
                }
                start = end;
            }
            if idx[start].is_none() {
                extras.extend(args[start..next].iter().cloned());
                start = next;
            }
            // consume_optional
            let mut t = idx[start].clone().unwrap();
            let mut tuples: Vec<(usize, Vec<String>)> = vec![];
            let stop;
            loop {
                let Some(ai) = t.action else {
                    extras.push(args[start].clone());
                    stop = start + 1;
                    break;
                };
                let a = &self.args[ai];
                if let Some(ex) = t.explicit.clone() {
                    let count = if a.nargs == Nargs::Zero { 0 } else { 1 };
                    let second = t.option.chars().nth(1).unwrap_or('-');
                    if count == 0 && second != '-' && !ex.is_empty() {
                        let first: char = ex.chars().next().unwrap();
                        if t.sep || first == '-' {
                            return Err(PErr::Arg(arg_name(a), format!("ignored explicit argument {}", py_repr(&ex))));
                        }
                        tuples.push((ai, vec![]));
                        let opt = format!("-{first}");
                        let rest: String = ex.chars().skip(1).collect();
                        let map = self.option_actions();
                        match map.iter().find(|(k, _)| *k == opt) {
                            Some((_, j)) => {
                                t = match rest.strip_prefix('=') {
                                    _ if rest.is_empty() => OptTuple { action: Some(*j), option: opt, explicit: None, sep: false },
                                    Some(r) => OptTuple { action: Some(*j), option: opt, explicit: Some(r.into()), sep: true },
                                    None => OptTuple { action: Some(*j), option: opt, explicit: Some(rest), sep: false },
                                };
                            }
                            None => {
                                extras.push(format!("-{ex}"));
                                stop = start + 1;
                                break;
                            }
                        }
                    } else if count == 1 {
                        tuples.push((ai, vec![ex]));
                        stop = start + 1;
                        break;
                    } else {
                        return Err(PErr::Arg(arg_name(a), format!("ignored explicit argument {}", py_repr(&ex))));
                    }
                } else {
                    let from = start + 1;
                    let re = Regex::new(&format!("^{}", nargs_pattern(a.nargs, true))).unwrap();
                    let count = match re.captures(&pattern[from..]) {
                        Some(c) => c.get(1).map_or(0, |m| m.len()),
                        None => {
                            let msg = match a.nargs {
                                Nargs::One => "expected one argument",
                                Nargs::Opt => "expected at most one argument",
                                Nargs::Plus => "expected at least one argument",
                                _ => "expected arguments",
                            };
                            return Err(PErr::Arg(arg_name(a), msg.into()));
                        }
                    };
                    tuples.push((ai, args[from..from + count].to_vec()));
                    stop = from + count;
                    break;
                }
            }
            for (ai, strings) in tuples {
                seen.push(ai);
                self.take_action(ai, &strings, ns, unrec)?;
            }
            start = stop;
        }
        let stop = consume_positionals!(start);
        extras.extend(args[stop..].iter().cloned());
        let missing: Vec<String> = self.args.iter().enumerate()
            .filter(|(i, a)| a.required && !seen.contains(i)).map(|(_, a)| arg_name(a)).collect();
        if !missing.is_empty() {
            return Err(PErr::Plain(format!("the following arguments are required: {}", missing.join(", "))));
        }
        Ok(extras)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hyphen_chunks() {
        let c = |s: &str| tw_chunks(&s.chars().collect::<Vec<_>>());
        assert_eq!(c("use --min-confidence now"), ["use", " ", "--min-", "confidence", " ", "now"]);
        assert_eq!(c("warm-up a-b"), ["warm-", "up", " ", "a-b"]);
        assert_eq!(c("this--that"), ["this", "--", "that"]);
    }

    #[test]
    fn repr_quotes() {
        assert_eq!(py_repr("a'b"), "\"a'b\"");
        assert_eq!(py_repr("x\u{a0}"), "'x\\xa0'");
    }
}

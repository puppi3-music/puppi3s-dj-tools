"""Write crates/app/src/spec.rs, the Rust CLI's commands and options, from cli.py's argparse parser (docs/RUST.md
stage 14), so both CLIs take the same options with the same help. Run after changing cli.py's options, until
stage 15 removes Python (then spec.rs is edited by hand):

    .venv/bin/python scripts/gen_cli_spec.py
"""
from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "crates/app/src/spec.rs"
sys.path.insert(0, str(ROOT / ".claude/skills/update-docs/scripts"))


def rs(s: str) -> str:
    return json.dumps(s, ensure_ascii=False)


def val(v) -> str:
    if v is None:
        return "Json::Null"
    if isinstance(v, bool):
        return f"Json::Bool({str(v).lower()})"
    if isinstance(v, int):
        return f"Json::Int({v})"
    if isinstance(v, float):
        return f"Json::Float({v!r}_f64)"
    if isinstance(v, str):
        return f"Json::Str({rs(v)}.into())"
    if isinstance(v, list) and not v:
        return "Json::List(vec![])"
    raise SystemExit(f"default {v!r}: not handled")


NARGS = {None: "One", "?": "Opt", "*": "Star", "+": "Plus", 0: "Zero"}


def arg(a: argparse.Action) -> str:
    kind = type(a).__name__
    if kind == "_StoreTrueAction":
        out = f"Arg::flag(&[{', '.join(map(rs, a.option_strings))}], {rs(a.dest)})"
    else:
        if kind not in ("_StoreAction", "_AppendAction"):
            raise SystemExit(f"{a.dest}: action {kind} not handled")
        out = (f"Arg::opt(&[{', '.join(map(rs, a.option_strings))}], {rs(a.dest)})" if a.option_strings
               else f"Arg::pos({rs(a.dest)})")
        if kind == "_AppendAction":
            out += ".append()"
        if a.nargs is not None:
            out += f".nargs(Nargs::{NARGS[a.nargs]})"
        if a.type is not None:
            out += {int: ".ty(Ty::Int)", float: ".ty(Ty::Float)"}[a.type]
        if a.choices is not None:
            out += f".choices(&[{', '.join(map(rs, a.choices))}])"
        if a.default is not None:
            out += f".default({val(a.default)})"
        if a.const is not None:
            out += f".konst({val(a.const)})"
        if a.metavar is not None:
            out += f".metavar({rs(a.metavar)})"
        if a.required and a.option_strings:
            out += ".required()"
    if a.help is not None:
        if "%" in a.help.replace("%%", ""):
            raise SystemExit(f"{a.dest}: help with % formatting not handled")
        out += f".help({rs(a.help)})"
    return out


def main() -> None:
    from doc_drift import cli_parser

    ap = cli_parser()
    sub = next(a for a in ap._actions if isinstance(a, argparse._SubParsersAction))
    helps = {c.dest: c.help for c in sub._choices_actions}
    lines = [
        "//! The commands and options of the CLI, written by scripts/gen_cli_spec.py from cli.py's parser (both CLIs",
        "//! take the same options until stage 15; then this file is edited by hand).",
        "// @generated",
        "",
        "use crate::argparse::{Arg, Nargs, Parser, Ty};",
        "use store::pyjson::Json;",
        "",
        "#[rustfmt::skip]",
        "pub fn parser(prog: &str) -> Parser {",
        f"    let mut ap = Parser::new(prog, {('Some(' + rs(ap.description) + ')') if ap.description else 'None'});",
        f"    ap.subparsers({rs(sub.dest)});",
    ]
    for name, sp in sub.choices.items():
        default_prog = f"{ap.prog} {name}"
        prog = "None" if sp.prog == default_prog else f"Some({rs(sp.prog)})"  # a prog given in cli.py is fixed
        h = helps.get(name)
        lines.append("    {")
        acts = [a for a in sp._actions if not isinstance(a, argparse._HelpAction)]
        lines.append(f"        {'let p' if acts else 'let _'} = ap.add_parser({rs(name)}, {('Some(' + rs(h) + ')') if h is not None else 'None'}, "
                     f"{prog}, {('Some(' + rs(sp.description) + ')') if sp.description else 'None'});")
        for a in acts:
            lines.append(f"        p.add({arg(a)});")
        lines.append("    }")
    lines += ["    ap", "}", ""]
    OUT.write_text("\n".join(lines), encoding="utf-8")
    print(f"wrote {OUT.relative_to(ROOT)}")


if __name__ == "__main__":
    main()

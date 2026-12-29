//! Where the source code of a language is best cut: before its declarations, then before its
//! instructions, then at the lines and at the words.

/// Languages of the Code Text Splitter, with the words that start a declaration, then an
/// instruction. A level of the list is tried before the next one.
#[rustfmt::skip]
const LANGUAGES: &[(&str, &[&str])] = &[
    ("c", &["\nstruct ", "\nenum ", "\nunion ", "\ntypedef ", "\nstatic ", "\nvoid ", "\nint ", "\nchar ", "\nfloat ", "\ndouble ", "\nif ", "\nfor ", "\nwhile ", "\nswitch ", "\ncase "]),
    ("cobol", &["\nIDENTIFICATION DIVISION.", "\nENVIRONMENT DIVISION.", "\nDATA DIVISION.", "\nPROCEDURE DIVISION.", "\nWORKING-STORAGE SECTION.", "\nLINKAGE SECTION.", "\nFILE SECTION.", "\nPERFORM ", "\nIF ", "\nEVALUATE ", "\nREAD ", "\nWRITE ", "\nMOVE ", "\nDISPLAY ", "\nSTOP RUN."]),
    ("cpp", &["\nnamespace ", "\nclass ", "\nstruct ", "\ntemplate", "\nenum ", "\nvoid ", "\nint ", "\nfloat ", "\ndouble ", "\nif ", "\nfor ", "\nwhile ", "\nswitch ", "\ncase "]),
    ("csharp", &["\nnamespace ", "\ninterface ", "\nenum ", "\nclass ", "\nrecord ", "\ndelegate ", "\nabstract ", "\npublic ", "\nprotected ", "\nprivate ", "\nstatic ", "\nreturn ", "\nif ", "\nfor ", "\nforeach ", "\nwhile ", "\nswitch ", "\ncase ", "\ntry "]),
    ("elixir", &["\ndefmodule ", "\ndefprotocol ", "\ndefmacro ", "\ndef ", "\ndefp ", "\nif ", "\nunless ", "\ncase ", "\ncond ", "\nwith ", "\nfor ", "\ndo "]),
    ("go", &["\nfunc ", "\ntype ", "\nvar ", "\nconst ", "\nif ", "\nfor ", "\nswitch ", "\ncase "]),
    ("haskell", &["\nmodule ", "\nimport ", "\ntype ", "\nnewtype ", "\ndata ", "\nclass ", "\ninstance ", "\nmain :: ", "\nwhere ", "\nlet ", "\nin ", "\ndo ", "\ncase ", "\n| "]),
    ("html", &["<body", "<main", "<section", "<article", "<div", "<header", "<footer", "<nav", "<h1", "<h2", "<h3", "<h4", "<h5", "<h6", "<table", "<tr", "<ul", "<ol", "<li", "<p", "<br", "<td", "<th", "<span", "<head", "<style", "<script", "<meta", "<title"]),
    ("java", &["\nclass ", "\ninterface ", "\nenum ", "\npublic ", "\nprotected ", "\nprivate ", "\nstatic ", "\nif ", "\nfor ", "\nwhile ", "\nswitch ", "\ncase "]),
    ("js", &["\nexport ", "\nclass ", "\nfunction ", "\nasync function ", "\nconst ", "\nlet ", "\nvar ", "\nif ", "\nfor ", "\nwhile ", "\nswitch ", "\ncase ", "\ndefault "]),
    ("kotlin", &["\nclass ", "\nobject ", "\ninterface ", "\npublic ", "\nprotected ", "\nprivate ", "\ninternal ", "\ncompanion ", "\nfun ", "\nval ", "\nvar ", "\nif ", "\nfor ", "\nwhile ", "\nwhen ", "\nelse "]),
    ("latex", &["\n\\chapter{", "\n\\section{", "\n\\subsection{", "\n\\subsubsection{", "\n\\begin{enumerate}", "\n\\begin{itemize}", "\n\\begin{description}", "\n\\begin{list}", "\n\\begin{quote}", "\n\\begin{quotation}", "\n\\begin{verse}", "\n\\begin{verbatim}", "\n\\begin{align}", "$$", "$"]),
    ("lua", &["\nlocal function ", "\nfunction ", "\nlocal ", "\nif ", "\nfor ", "\nwhile ", "\nrepeat "]),
    ("markdown", &["\n## ", "\n### ", "\n#### ", "\n##### ", "\n###### ", "```\n\n", "\n\n---\n\n"]),
    ("php", &["\nnamespace ", "\nclass ", "\ninterface ", "\ntrait ", "\nfunction ", "\npublic ", "\nprotected ", "\nprivate ", "\nif ", "\nforeach ", "\nfor ", "\nwhile ", "\ndo ", "\nswitch ", "\ncase "]),
    ("powershell", &["\nclass ", "\nfunction ", "\nfilter ", "\nparam ", "\nif ", "\nforeach ", "\nfor ", "\nwhile ", "\nswitch ", "\ntry "]),
    ("proto", &["\nmessage ", "\nservice ", "\nenum ", "\noption ", "\nimport ", "\nsyntax "]),
    ("python", &["\nclass ", "\ndef ", "\nasync def ", "\n\tdef ", "\n    def "]),
    ("rst", &["\n===", "\n---", "\n***", "\n.. "]),
    ("ruby", &["\nmodule ", "\nclass ", "\ndef ", "\nif ", "\nunless ", "\nwhile ", "\nfor ", "\ndo ", "\nbegin ", "\nrescue "]),
    ("rust", &["\nmod ", "\nimpl ", "\ntrait ", "\npub ", "\nstruct ", "\nenum ", "\nfn ", "\nconst ", "\nlet ", "\nif ", "\nwhile ", "\nfor ", "\nloop ", "\nmatch "]),
    ("scala", &["\nclass ", "\nobject ", "\ntrait ", "\ndef ", "\nval ", "\nvar ", "\nif ", "\nfor ", "\nwhile ", "\nmatch ", "\ncase "]),
    ("sol", &["\npragma ", "\nusing ", "\ncontract ", "\ninterface ", "\nlibrary ", "\nconstructor ", "\ntype ", "\nfunction ", "\nevent ", "\nmodifier ", "\nerror ", "\nstruct ", "\nenum ", "\nif ", "\nfor ", "\nwhile ", "\ndo while ", "\nassembly "]),
    ("swift", &["\nclass ", "\nstruct ", "\nenum ", "\nprotocol ", "\nextension ", "\nfunc ", "\nif ", "\nfor ", "\nwhile ", "\ndo ", "\nswitch ", "\ncase "]),
    ("ts", &["\nexport ", "\nenum ", "\ninterface ", "\nnamespace ", "\ntype ", "\nclass ", "\nfunction ", "\nasync function ", "\nconst ", "\nlet ", "\nvar ", "\nif ", "\nfor ", "\nwhile ", "\nswitch ", "\ncase ", "\ndefault "]),
];

pub fn separators(language: &str) -> Option<Vec<String>> {
    let (_, own) = LANGUAGES.iter().find(|l| l.0 == language)?;
    let last = ["\n\n", "\n", " ", ""];
    Some(own.iter().chain(&last).map(|s| s.to_string()).collect())
}

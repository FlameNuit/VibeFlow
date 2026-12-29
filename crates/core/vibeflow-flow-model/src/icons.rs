//! Icons shared by the editor and the server (`GET /node-icon/:name`).

/// Paths on a 24×24 grid, drawn with a 1.6 px stroke.
pub fn icon_path(name: &str) -> &'static str {
    match name {
        "chat" => "M4 5h16v11H9l-5 4zM8 9h8M8 12h5",
        "flow" => "M4 4h6v5H4zM14 15h6v5h-6zM7 9v4a4 4 0 0 0 4 4h3",
        "list" => "M4 6l1.5 1.5L8 5M4 12l1.5 1.5L8 11M4 18l1.5 1.5L8 17M11 6h9M11 12h9M11 18h9",
        "store" => {
            "M4 10v10h16V10M3 7l2-4h14l2 4a3 3 0 0 1-6 0 3 3 0 0 1-6 0 3 3 0 0 1-6 0M10 20v-6h4v6"
        }
        "tool" => {
            "M14 7a4 4 0 0 1 5-4l-2.5 2.5 2 2L21 5a4 4 0 0 1-5 5l-8.500 8.500a2 2 0 0 1-3-3L13 7z"
        }
        "lock" => "M6 11h12v9H6zM9 11V7a3 3 0 0 1 6 0v4M12 15v2",
        "var" => "M8 4c-3 4-3 12 0 16M16 4c3 4 3 12 0 16M10 9l4 6M14 9l-4 6",
        "key" => "M15 4a5 5 0 1 1-3.500 8.500L5 19H3v-3l7-7A5 5 0 0 1 15 4M16 8h.01",
        "book" => "M5 4h13v16H7a2 2 0 0 1-2-2zM5 18a2 2 0 0 1 2-2h11M9 8h5",
        "gauge" => "M4 18a9 9 0 1 1 16 0M12 14l4-5M12 14h.01",
        "note" => "M5 4h14v11l-5 5H5zM14 20v-5h5M8 8h8M8 12h5",
        "logs" => "M5 3h10l4 4v14H5zM9 10h6M9 14h6M9 18h3",
        "users" => {
            "M9 11a3.500 3.500 0 1 0 0-7 3.500 3.500 0 0 0 0 7M3 20v-1a6 6 0 0 1 12 0v1M16 4.500a3.500 3.500 0 0 1 0 6.500M18 14a6 6 0 0 1 3 5v1"
        }
        "user" => "M12 11a4 4 0 1 0 0-8 4 4 0 0 0 0 8M5 21v-1a7 7 0 0 1 14 0v1",
        "plus" => "M12 5v14M5 12h14",
        "minus" => "M5 12h14",
        "x" => "M6 6l12 12M18 6L6 18",
        "check" => "M5 12l5 5L20 7",
        "trash" => "M4 7h16M10 11v6M14 11v6M6 7l1 13h10l1-13M9 7V4h6v3",
        "edit" => "M4 20h4L19 9l-4-4L4 16zM13 7l4 4",
        "copy" => "M8 8h12v12H8zM16 8V4H4v12h4",
        "search" => "M10 17a7 7 0 1 0 0-14 7 7 0 0 0 0 14M20 20l-5-5",
        "back" => "M5 12h14M5 12l6-6M5 12l6 6",
        "right" => "M9 6l6 6-6 6",
        "down" => "M6 9l6 6 6-6",
        "up" => "M6 15l6-6 6 6",
        "save" => "M5 4h11l3 3v13H5zM8 4v5h7V4M9 14h6v6H9z",
        "settings" => {
            "M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6M12 3v3M12 18v3M3 12h3M18 12h3M5.600 5.600l2.100 2.100M16.300 16.300l2.100 2.100M18.400 5.600l-2.100 2.100M7.700 16.300l-2.100 2.100"
        }
        "code" => "M8 7l-5 5 5 5M16 7l5 5-5 5M14 4l-4 16",
        "undo" => "M9 14l-5-5 5-5M4 9h10a6 6 0 0 1 0 12h-3",
        "redo" => "M15 14l5-5-5-5M20 9H10a6 6 0 0 0 0 12h3",
        "fit" => "M4 8V4h4M16 4h4v4M20 16v4h-4M8 20H4v-4",
        "magnet" => "M5 4h4v9a3 3 0 0 0 6 0V4h4v9a7 7 0 0 1-14 0zM5 8h4M15 8h4",
        "checklist" => {
            "M10 5h10M10 12h10M10 19h10M3 5l1.500 1.500L7 4M3 12l1.500 1.500L7 11M3 19l1.500 1.500L7 18"
        }
        "send" => "M10 14L21 3M21 3l-7 18-4-7-7-4z",
        "stop" => "M6 6h12v12H6z",
        "refresh" => "M20 11a8 8 0 0 0-14-5L4 8M4 4v4h4M4 13a8 8 0 0 0 14 5l2-2M20 20v-4h-4",
        "branch" => {
            "M7 4a2 2 0 1 0 0 4a2 2 0 1 0 0-4M7 16a2 2 0 1 0 0 4a2 2 0 1 0 0-4M17 4a2 2 0 1 0 0 4a2 2 0 1 0 0-4M7 8v8M17 8a6 6 0 0 1-6 6H7"
        }
        "menu" => "M4 6h16M4 12h16M4 18h16",
        "more" => "M5 12h.01M12 12h.01M19 12h.01",
        "sun" => {
            "M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8M12 2v2M12 20v2M2 12h2M20 12h2M5 5l1.400 1.400M17.600 17.600L19 19M19 5l-1.400 1.400M6.400 17.600L5 19"
        }
        "moon" => "M12 3a7 7 0 0 0 9 9 9 9 0 1 1-9-9z",
        "download" => "M12 4v11M7 11l5 5 5-5M4 20h16",
        "upload" => "M12 16V5M7 9l5-5 5 5M4 20h16",
        "info" => "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18M12 11v5M12 8h.01",
        "alert" => "M12 4L2.500 20h19zM12 10v4M12 17h.01",
        "eye" => "M2 12c5-8 15-8 20 0-5 8-15 8-20 0M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6",
        "eyeoff" => {
            "M3 3l18 18M10 6.200C14.500 5.200 19 7.200 22 12a18 18 0 0 1-2.500 3.200M6 7.500A17 17 0 0 0 2 12c3.500 5.600 9.400 7.300 14.500 5"
        }
        "folder" => "M3 6h6l2 2h10v11H3z",
        "star" => {
            "M12 3l2.700 5.700 6.300.800-4.600 4.300 1.200 6.200L12 17l-5.600 3 1.200-6.200L3 9.500l6.300-.800z"
        }
        "bolt" => "M13 3L5 14h6l-1 7 8-11h-6z",
        "play" => "M7 4v16l13-8z",
        "robot" => "M6 8h12v10H6zM12 8V4M9 12v2M15 12v2M3 12v3M21 12v3",
        "brain" => {
            "M9 4a3 3 0 0 0-3 3 3.500 3.500 0 0 0-1 6 3.500 3.500 0 0 0 4 6 3 3 0 0 0 3-1V6a2.500 2.500 0 0 0-3-2M15 4a3 3 0 0 1 3 3 3.500 3.500 0 0 1 1 6 3.500 3.500 0 0 1-4 6 3 3 0 0 1-3-1"
        }
        "split" => "M4 12h5l6-6h5M9 12l6 6h5M17 3l3 3-3 3M17 15l3 3-3 3",
        "repeat" => "M4 12V9a3 3 0 0 1 3-3h13M17 3l3 3-3 3M20 12v3a3 3 0 0 1-3 3H4M7 21l-3-3 3-3",
        "globe" => {
            "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18M3 12h18M12 3c4 5 4 13 0 18M12 3c-4 5-4 13 0 18"
        }
        "db" => "M4 6c0-4 16-4 16 0v12c0 4-16 4-16 0zM4 6c0 4 16 4 16 0M4 12c0 4 16 4 16 0",
        "pin" => "M9 4h6l-1 6 4 4H6l4-4zM12 14v7",
        "clip" => "M15 7l-7 7a2 2 0 0 0 3 3l8-8a4 4 0 0 0-6-6l-8 8a6 6 0 0 0 9 9l6-6",
        "image" => "M4 5h16v14H4zM4 16l5-5 4 4 2-2 5 5M15.500 9h.01",
        "volume" => "M4 9v6h4l5 4V5L8 9zM16 9a4 4 0 0 1 0 6M18.5 6.5a8 8 0 0 1 0 11",
        "mic" => "M9 5a3 3 0 0 1 6 0v6a3 3 0 0 1-6 0zM5 11a7 7 0 0 0 14 0M12 18v3",
        "thumbup" => {
            "M7 11v9H4v-9zM7 11l4-8a2 2 0 0 1 2 2v4h5a2 2 0 0 1 2 2.500l-2 7a2 2 0 0 1-2 1.500H7"
        }
        "thumbdown" => {
            "M7 13V4H4v9zM7 13l4 8a2 2 0 0 0 2-2v-4h5a2 2 0 0 0 2-2.500l-2-7A2 2 0 0 0 16 4H7"
        }
        "logout" => "M14 8V4H4v16h10v-4M9 12h12M18 9l3 3-3 3",
        "clock" => "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18M12 7v5l3 3",
        "share" => {
            "M6 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6M18 9a3 3 0 1 0 0-6 3 3 0 0 0 0 6M18 21a3 3 0 1 0 0-6 3 3 0 0 0 0 6M8.700 10.700l6.600-3.400M8.700 13.300l6.600 3.400"
        }
        "expand" => "M14 4h6v6M20 4l-7 7M10 20H4v-6M4 20l7-7",
        "sparkles" => "M10 4l2 5 5 2-5 2-2 5-2-5-5-2 5-2zM18 3v4M16 5h4M18 16v4M16 18h4",
        _ => "M5 5h14v14H5z",
    }
}

/// Icon of a node, a tool or a model.
pub fn node_icon(name: &str) -> &'static str {
    match name {
        "startAgentflow" => "play",
        "llmAgentflow" => "brain",
        "agentAgentflow" => "robot",
        "conditionAgentflow" => "split",
        "conditionAgentAgentflow" => "sparkles",
        "humanInputAgentflow" => "user",
        "loopAgentflow" | "iterationAgentflow" => "repeat",
        "directReplyAgentflow" => "chat",
        "customFunctionAgentflow" => "code",
        "toolAgentflow" => "tool",
        "retrieverAgentflow" => "db",
        "httpAgentflow" => "globe",
        "executeFlowAgentflow" => "flow",
        "stickyNoteAgentflow" => "note",
        "readTool" | "lsTool" => "folder",
        "writeTool" | "editTool" => "edit",
        "deleteTool" => "trash",
        "grepTool" => "search",
        "bashTool" => "code",
        "gitTool" => "share",
        "playwrightMCP" | "chromeDevToolsMCP" | "customMCP" | "customMcpServerTool" => "globe",
        "calculator" => "plus",
        "currentDateTime" => "clock",
        // Generic icons for the marks of the search services (R7).
        "tavilyAPI" | "braveSearchAPI" | "serper" | "serpAPI" | "searchAPI" | "exaSearch"
        | "googleCustomSearch" | "searXNG" => "search",
        "arxiv" => "book",
        "webScraperTool" | "webBrowser" | "composio" => "globe",
        "wolframAlpha" => "calculator",
        "jsonPathExtractor" | "codeInterpreterE2B" => "code",
        n if n.starts_with("requests") => "globe",
        n if n.starts_with("chat") || n.ends_with("Chat") => "brain",
        _ => "tool",
    }
}

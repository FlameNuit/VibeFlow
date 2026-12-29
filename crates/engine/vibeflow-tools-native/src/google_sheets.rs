//! Google Sheets tools: spreadsheets and their values, for the connected Google account.

use crate::account::{AccountTool, Action, Arg, Service, google, google_id, kept};
use crate::{arg_bool, arg_str, arg_u64};
use reqwest::Method;
use serde_json::{Map, Value, json};
use vibeflow_node_api::NodeError;
use vibeflow_node_api::runtime::ToolCallContext;

pub const GOOGLE_SHEETS: &str = "googleSheetsTool";

const SPREADSHEET: Arg = (
    "spreadsheetId",
    "string",
    "Identifier or address of the spreadsheet",
    true,
);
const RANGE: Arg = (
    "range",
    "string",
    "Cells in A1 notation: Sheet1!A1:C10, A1:B2 or Sheet1",
    true,
);
const RANGES: Arg = (
    "ranges",
    "string",
    "Ranges in A1 notation, separated by commas: Sheet1!A1:B2,Sheet2!C1:C9",
    true,
);
const VALUES: &str = "Values as a JSON list of rows: [[\"Name\", \"Total\"], [\"Ada\", 12]]";
const INPUT: Arg = (
    "valueInputOption",
    "string",
    "USER_ENTERED (default): dates and formulas are understood as if typed; RAW: kept as they are",
    false,
);
const DIMENSION: Arg = (
    "majorDimension",
    "string",
    "ROWS (default) or COLUMNS: what each inner list is",
    false,
);
const RENDER: Arg = (
    "valueRenderOption",
    "string",
    "FORMATTED_VALUE (default), UNFORMATTED_VALUE or FORMULA",
    false,
);
const DATES: Arg = (
    "dateTimeRenderOption",
    "string",
    "FORMATTED_STRING (default) or SERIAL_NUMBER, for the dates that are not formatted values",
    false,
);
const LOCALE: Arg = (
    "locale",
    "string",
    "Language of the formats, for example fr_FR",
    false,
);
const ZONE: Arg = (
    "timeZone",
    "string",
    "Time zone, for example Europe/Paris",
    false,
);

const SPREADSHEETS: &[Action] = &[
    Action {
        action: "createSpreadsheet",
        function: "create_spreadsheet",
        description: "Creates a spreadsheet",
        args: &[
            ("title", "string", "Title of the spreadsheet", true),
            (
                "sheetCount",
                "integer",
                "Number of sheets (default 1, at most 200)",
                false,
            ),
            LOCALE,
            ZONE,
        ],
    },
    Action {
        action: "getSpreadsheet",
        function: "get_spreadsheet",
        description: "Gives the title and the sheets of a spreadsheet, with their size",
        args: &[
            SPREADSHEET,
            (
                "includeGridData",
                "boolean",
                "true: the content of the cells too. Prefer get_values to read a range.",
                false,
            ),
            (
                "ranges",
                "string",
                "Only these ranges, in A1 notation, separated by commas",
                false,
            ),
        ],
    },
    Action {
        action: "updateSpreadsheet",
        function: "update_spreadsheet",
        description: "Changes the title, the language or the time zone of a spreadsheet",
        args: &[
            SPREADSHEET,
            ("title", "string", "New title", false),
            LOCALE,
            ZONE,
        ],
    },
];

const CELLS: &[Action] = &[
    Action {
        action: "getValues",
        function: "get_values",
        description: "Reads the values of a range",
        args: &[SPREADSHEET, RANGE, RENDER, DATES, DIMENSION],
    },
    Action {
        action: "updateValues",
        function: "update_values",
        description: "Writes values in a range, over what it holds",
        args: &[
            SPREADSHEET,
            RANGE,
            ("values", "string", VALUES, true),
            INPUT,
            DIMENSION,
        ],
    },
    Action {
        action: "appendValues",
        function: "append_values",
        description: "Adds rows after the table found in a range",
        args: &[
            SPREADSHEET,
            RANGE,
            ("values", "string", VALUES, true),
            INPUT,
            (
                "insertDataOption",
                "string",
                "OVERWRITE (default): writes in the cells below the table; INSERT_ROWS: inserts new rows",
                false,
            ),
            DIMENSION,
        ],
    },
    Action {
        action: "clearValues",
        function: "clear_values",
        description: "Empties a range. The formats stay.",
        args: &[SPREADSHEET, RANGE],
    },
    Action {
        action: "batchGetValues",
        function: "batch_get_values",
        description: "Reads the values of several ranges",
        args: &[SPREADSHEET, RANGES, RENDER, DATES, DIMENSION],
    },
    Action {
        action: "batchUpdateValues",
        function: "batch_update_values",
        description: "Writes values in several ranges, over what they hold",
        args: &[
            SPREADSHEET,
            (
                "values",
                "string",
                "JSON list of ranges with their rows: [{\"range\": \"Sheet1!A1:B1\", \"values\": [[\"Ada\", 12]]}]",
                true,
            ),
            INPUT,
            DIMENSION,
        ],
    },
    Action {
        action: "batchClearValues",
        function: "batch_clear_values",
        description: "Empties several ranges. The formats stay.",
        args: &[SPREADSHEET, RANGES],
    },
];

pub(crate) static SERVICE: Service = Service {
    node: GOOGLE_SHEETS,
    label: "Google Sheets",
    host: "Google",
    base: |env, _| google(env, "https://sheets.googleapis.com", "/v4"),
    type_input: "sheetsType",
    kinds: &[
        ("spreadsheet", "spreadsheetActions", SPREADSHEETS),
        ("values", "valuesActions", CELLS),
    ],
    input: |action, arg| match (action, arg) {
        ("getSpreadsheet", "ranges") => String::new(),
        _ => arg.to_string(),
    },
};

const FIELDS: &str = "spreadsheetId,spreadsheetUrl,properties(title,locale,timeZone),sheets(properties(sheetId,title,index,hidden,gridProperties(rowCount,columnCount))";

pub(crate) async fn run(
    t: &AccountTool,
    args: &Value,
    ctx: &ToolCallContext,
) -> Result<Value, NodeError> {
    let a = |k: &str| arg_str(args, k).trim().to_string();
    let or = |k: &str, d: &str| match a(k) {
        v if v.is_empty() => d.to_string(),
        v => v,
    };
    let (post, action) = (Method::POST, t.action.action);
    if action == "createSpreadsheet" {
        let count = arg_u64(args, "sheetCount").unwrap_or(1).clamp(1, 200);
        let sheets: Vec<Value> = (1..=count)
            .map(|i| json!({"properties": {"title": format!("Sheet{i}")}}))
            .collect();
        let b = json!({"properties": properties(args), "sheets": sheets});
        let v = t.send(post, &["spreadsheets"], Some(b), ctx).await?;
        return Ok(shown(&v));
    }
    let id = google_id(t, args, "spreadsheetId")?;
    // Verb of the values of several ranges.
    let all = |verb: &str| {
        [
            "spreadsheets".to_string(),
            id.clone(),
            format!("values:{verb}"),
        ]
    };
    let range = a("range");
    let dimension = or("majorDimension", "ROWS");
    let mut reading = vec![
        ("majorDimension", dimension.clone()),
        (
            "valueRenderOption",
            or("valueRenderOption", "FORMATTED_VALUE"),
        ),
        (
            "dateTimeRenderOption",
            or("dateTimeRenderOption", "FORMATTED_STRING"),
        ),
    ];
    let ranges = split(&a("ranges"));
    let input = ("valueInputOption", or("valueInputOption", "USER_ENTERED"));
    match action {
        "getSpreadsheet" => {
            let grid = arg_bool(args, "includeGridData", false);
            // A field mask decides by itself whether the cells are given.
            let data = ",data(startRow,startColumn,rowData(values(formattedValue)))";
            let fields = format!("{FIELDS}{})", if grid { data } else { "" });
            let mut query = vec![("fields", fields)];
            query.extend(ranges.into_iter().map(|r| ("ranges", r)));
            Ok(shown(&t.get(&["spreadsheets", &id], &query, ctx).await?))
        }
        "updateSpreadsheet" => {
            let p = properties(args);
            if p.is_empty() {
                return Err(t.error("give at least one value to change"));
            }
            let fields = p.keys().cloned().collect::<Vec<_>>().join(",");
            let b = json!({"requests": [{"updateSpreadsheetProperties": {"properties": p, "fields": fields}}]});
            let last = format!("{id}:batchUpdate");
            t.send(post, &["spreadsheets", &last], Some(b), ctx).await?;
            let mut out = json!({"spreadsheetId": id, "updated": true});
            out["properties"] = json!(p);
            Ok(out)
        }
        "getValues" => {
            let path = ["spreadsheets", &id, "values", &range];
            t.get(&path, &reading, ctx).await
        }
        "updateValues" | "appendValues" => {
            let rows = rows(&args["values"]).map_err(|m| t.error(m))?;
            let b = json!({"range": range, "majorDimension": dimension, "values": rows});
            let mut query = vec![input];
            let (method, last) = if action == "updateValues" {
                (Method::PUT, range)
            } else {
                query.push(("insertDataOption", or("insertDataOption", "OVERWRITE")));
                (post, format!("{range}:append"))
            };
            let url = t.url(&["spreadsheets", &id, "values", &last], &query)?;
            t.request(method, url, Some(&b), ctx).await
        }
        "clearValues" => {
            let last = format!("{range}:clear");
            let path = ["spreadsheets", &id, "values", &last];
            t.send(post, &path, Some(json!({})), ctx).await
        }
        "batchGetValues" => {
            reading.extend(ranges.into_iter().map(|r| ("ranges", r)));
            let path = all("batchGet");
            t.get(&path.each_ref().map(String::as_str), &reading, ctx)
                .await
        }
        "batchUpdateValues" => {
            let data = blocks(&args["values"], &dimension).map_err(|m| t.error(m))?;
            let b = json!({"valueInputOption": input.1, "data": data});
            let path = all("batchUpdate");
            let path = path.each_ref().map(String::as_str);
            let v = t.send(post, &path, Some(b), ctx).await?;
            Ok(kept(json!({
                "spreadsheetId": v["spreadsheetId"], "totalUpdatedCells": v["totalUpdatedCells"],
                "totalUpdatedRows": v["totalUpdatedRows"], "updatedRanges": v["responses"].as_array()
                    .into_iter().flatten().map(|r| &r["updatedRange"]).collect::<Vec<_>>(),
            })))
        }
        _ => {
            let path = all("batchClear");
            let path = path.each_ref().map(String::as_str);
            t.send(post, &path, Some(json!({"ranges": ranges})), ctx)
                .await
        }
    }
}

fn properties(args: &Value) -> Map<String, Value> {
    ["title", "locale", "timeZone"]
        .into_iter()
        .map(|k| (k.to_string(), arg_str(args, k).trim().to_string()))
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| (k, json!(v)))
        .collect()
}

/// Ranges separated by commas, or a JSON list. The name of a sheet between quotes can hold a comma.
fn split(text: &str) -> Vec<String> {
    if let Ok(list) = serde_json::from_str::<Vec<String>>(text) {
        return list;
    }
    let mut quoted = false;
    text.split(|c| {
        if c == '\'' {
            quoted = !quoted;
        }
        c == ',' && !quoted
    })
    .map(|r| r.trim().to_string())
    .filter(|r| !r.is_empty())
    .collect()
}

fn parsed(v: &Value) -> Result<Value, String> {
    match v {
        Value::String(s) => {
            serde_json::from_str(s).map_err(|e| format!("values is not valid JSON: {e}"))
        }
        v => Ok(v.clone()),
    }
}

/// Rows to write; a single row is accepted.
fn rows(v: &Value) -> Result<Value, String> {
    let v = parsed(v)?;
    match v.as_array() {
        Some(a) if !a.is_empty() && a.iter().all(Value::is_array) => Ok(v),
        Some(a) if !a.is_empty() && !a.iter().any(|x| x.is_array() || x.is_object()) => {
            Ok(json!([v]))
        }
        _ => Err("values is a list of rows, such as [[\"Ada\", 12]]".into()),
    }
}

/// Ranges with their rows.
fn blocks(v: &Value, dimension: &str) -> Result<Vec<Value>, String> {
    let v = parsed(v)?;
    let list = match v {
        Value::Array(a) => a,
        v => vec![v],
    };
    let wrong =
        || "values is a list such as [{\"range\": \"A1:B1\", \"values\": [[1, 2]]}]".to_string();
    if list.is_empty() {
        return Err(wrong());
    }
    list.iter()
        .map(|b| {
            let range = b["range"].as_str().ok_or_else(wrong)?;
            let dimension = b["majorDimension"].as_str().unwrap_or(dimension);
            Ok(json!({"range": range, "majorDimension": dimension, "values": rows(&b["values"])?}))
        })
        .collect()
}

fn shown(v: &Value) -> Value {
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let sheets: Vec<Value> = list(&v["sheets"])
        .iter()
        .map(|s| {
            let p = &s["properties"];
            let data: Vec<Value> = list(&s["data"])
                .iter()
                .map(|d| {
                    let rows: Vec<Vec<Value>> = list(&d["rowData"])
                        .iter()
                        .map(|r| {
                            list(&r["values"])
                                .iter()
                                .map(|c| json!(c["formattedValue"].as_str().unwrap_or("")))
                                .collect()
                        })
                        .collect();
                    // Counted from 0, and absent when 0.
                    let at = |k: &str| d[k].as_u64().unwrap_or(0) + 1;
                    json!({"firstRow": at("startRow"), "firstColumn": at("startColumn"), "values": rows})
                })
                .collect();
            kept(json!({
                "sheetId": p["sheetId"], "title": p["title"], "hidden": p["hidden"],
                "rows": p["gridProperties"]["rowCount"], "columns": p["gridProperties"]["columnCount"], "data": data,
            }))
        })
        .collect();
    kept(json!({
        "spreadsheetId": v["spreadsheetId"], "title": v["properties"]["title"], "locale": v["properties"]["locale"],
        "timeZone": v["properties"]["timeZone"], "url": v["spreadsheetUrl"], "sheets": sheets,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_and_values() {
        assert_eq!(
            split("A1:B2, 'Ventes, 2026'!C1 ,"),
            ["A1:B2", "'Ventes, 2026'!C1"]
        );
        assert_eq!(split("[\"A1\", \"B2\"]"), ["A1", "B2"]);
        assert_eq!(rows(&json!("[1, null]")).unwrap(), json!([[1, null]]));
        assert_eq!(rows(&json!([["a"], ["b"]])).unwrap(), json!([["a"], ["b"]]));
        for bad in ["[]", "a,b", "{\"a\": 1}", "[[1], 2]"] {
            assert!(rows(&json!(bad)).is_err(), "{bad}");
        }
        assert_eq!(
            blocks(&json!("[{\"range\": \"A1\", \"values\": [1]}]"), "COLUMNS").unwrap(),
            [json!({"range": "A1", "majorDimension": "COLUMNS", "values": [[1]]})]
        );
        assert!(blocks(&json!("[[1, 2]]"), "ROWS").is_err());
    }
}

//! Gmail, Google, Outlook, Teams, Slack, Jira and Stripe in agents and Tool nodes, against a local fake service.

use super::*;
use std::sync::{Arc, Mutex};

type Seen = Arc<Mutex<Vec<(String, Value, String)>>>;

/// Records every request and accepts it.
async fn service() -> (String, Seen) {
    let seen = Seen::default();
    let log = seen.clone();
    let app = Router::new().fallback(move |req: Request<Body>| {
        let log = log.clone();
        async move {
            let (p, body) = req.into_parts();
            let bytes = to_bytes(body, 1 << 20).await.unwrap();
            log.lock().unwrap().push((
                format!("{} {}", p.method, p.uri),
                serde_json::from_slice(&bytes).unwrap_or_default(),
                p.headers["authorization"].to_str().unwrap().into(),
            ));
            axum::Json(json!({"ok": true, "version": "9.12.0", "id": "sent-1", "channel": "C1", "ts": "1.000001", "messages": [{"id": "m-krill", "threadId": "t"}], "value": [{"id": "g-krill"}]}))
        }
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (url, seen)
}

async fn app() -> (App, Seen) {
    let (url, seen) = service().await;
    let a = App::owned(&[
        ("GMAIL_API_URL", &url),
        ("SLACK_API_URL", &url),
        ("MICROSOFT_GRAPH_API_URL", &url),
        ("GOOGLE_API_URL", &url),
        ("STRIPE_API_URL", &url),
    ])
    .await;
    (a, seen)
}

pub async fn credential(a: &App, kind: &str, data: Value) -> String {
    let made = a
        .ok(
            Method::POST,
            "/credentials",
            json!({"name": "C", "credentialName": kind, "plainDataObj": data}),
        )
        .await;
    made["id"].as_str().unwrap().into()
}

pub async fn ask(a: &App, flow: Value, question: &str) -> String {
    let id = a.flow(flow).await;
    a.req(
        Method::POST,
        &format!("/internal-prediction/{id}"),
        json!({"question": question}),
    )
    .await
    .text
}

pub fn agent(inputs: Value) -> Value {
    let mut i = json!({"agentModel": "vibeflowMockChat", "agentModelConfig": {}, "agentReturnResponseAs": "userMessage", "agentUserMessage": ""});
    i.as_object_mut()
        .unwrap()
        .extend(inputs.as_object().unwrap().clone());
    json!({"nodes": [node("startAgentflow_0", "Start", chat_start()), node("agentAgentflow_0", "Agent", i)],
        "edges": [edge("startAgentflow_0", "agentAgentflow_0")]})
}

pub fn tool(name: &str, config: Value, args: &[(&str, &str)]) -> Value {
    let args: Vec<Value> = args
        .iter()
        .map(|(k, v)| json!({"inputArgName": k, "inputArgValue": v}))
        .collect();
    json!({"nodes": [
        node("startAgentflow_0", "Start", chat_start()),
        node("toolAgentflow_0", "Tool", json!({"toolAgentflowSelectedTool": name, "toolAgentflowSelectedToolConfig": config, "toolInputArgs": args})),
    ], "edges": [edge("startAgentflow_0", "toolAgentflow_0")]})
}

#[tokio::test]
async fn gmail_in_an_agent_and_in_a_tool_node() {
    let (a, seen) = app().await;
    let id = credential(&a, "gmailOAuth2", json!({"access_token": "very-secret"})).await;

    // Two chosen actions are two functions of the agent.
    let config = json!({"FLOWISE_CREDENTIAL_ID": id, "gmailType": "messages", "messageActions": ["listMessages", "sendMessage"],
        "messageTo": "ada@example.com", "messageSubject": "Hello", "messageBody": "Hi", "messageQuery": "is:unread"});
    let flow = agent(
        json!({"agentTools": [{"agentSelectedTool": "gmail", "agentSelectedToolConfig": config}]}),
    );
    let r = ask(&a, flow.clone(), "use tool list_messages now").await;
    assert!(r.contains("m-krill") && !r.contains("very-secret"), "{r}");
    let r = ask(&a, flow, "use tool send_message now").await;
    assert!(r.contains("sent-1"), "{r}");
    {
        let s = seen.lock().unwrap();
        assert_eq!(
            s[0].0,
            "GET /users/me/messages?maxResults=100&q=is%3Aunread"
        );
        assert_eq!(s[1].0, "POST /users/me/messages/send");
        assert_eq!(s[1].2, "Bearer very-secret");
    }

    // A Tool node runs every chosen action, and offers the arguments of all of them.
    let config = json!({"FLOWISE_CREDENTIAL_ID": id, "gmailType": "messages", "messageActions": "[\"modifyMessage\",\"trashMessage\"]", "messageAddLabelIds": "STARRED"});
    let r = ask(&a, tool("gmail", config.clone(), &[("id", "m1")]), "x").await;
    assert!(r.contains("sent-1"), "{r}");
    {
        let s = seen.lock().unwrap();
        assert_eq!(s[2].0, "POST /users/me/messages/m1/modify");
        assert_eq!(
            s[2].1,
            json!({"addLabelIds": ["STARRED"], "removeLabelIds": []})
        );
        assert_eq!(s[3].0, "POST /users/me/messages/m1/trash");
    }
    let args = a
        .ok(
            Method::POST,
            "/node-load-method/toolAgentflow",
            json!({"loadMethod": "listToolInputArgs", "inputs": {"toolAgentflowSelectedTool": "gmail", "toolAgentflowSelectedToolConfig": config}}),
        )
        .await;
    let names: Vec<&str> = args
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|o| o["name"].as_str())
        .collect();
    assert_eq!(names, ["id", "removeLabelIds"]);

    let r = ask(
        &a,
        tool("gmail", json!({"FLOWISE_CREDENTIAL_ID": id}), &[]),
        "x",
    )
    .await;
    assert!(r.contains("choose a type"), "{r}");
}

#[tokio::test]
async fn outlook_beside_gmail_and_teams_in_a_tool_node() {
    let (a, seen) = app().await;
    let google = credential(&a, "gmailOAuth2", json!({"access_token": "google-secret"})).await;
    let microsoft = credential(
        &a,
        "microsoftOutlookOAuth2",
        json!({"access_token": "microsoft-secret"}),
    )
    .await;

    // Both mailboxes have `send_message`: each function writes with its own account.
    let flow = agent(json!({"agentTools": [
        {"agentSelectedTool": "gmail", "agentSelectedToolConfig": {"FLOWISE_CREDENTIAL_ID": google, "gmailType": "messages",
            "messageActions": ["sendMessage"], "messageTo": "ada@example.com", "messageSubject": "S", "messageBody": "B"}},
        {"agentSelectedTool": "microsoftOutlook", "agentSelectedToolConfig": {"FLOWISE_CREDENTIAL_ID": microsoft, "outlookType": "message",
            "messageActions": "[\"sendMessage\",\"listMessages\"]", "toSendMessage": "ada@example.com"}}
    ]}));
    for (function, call, token) in [
        (
            "send_message",
            "POST /users/me/messages/send",
            "google-secret",
        ),
        (
            "microsoftOutlook_send_message",
            "POST /me/sendMail",
            "microsoft-secret",
        ),
    ] {
        let r = ask(&a, flow.clone(), &format!("use tool {function} now")).await;
        assert!(!r.contains("-secret"), "{r}");
        let last = seen.lock().unwrap().last().cloned().unwrap();
        assert_eq!((last.0.as_str(), last.2), (call, format!("Bearer {token}")));
    }
    let r = ask(&a, flow, "use tool list_messages now").await;
    assert!(r.contains("g-krill"), "{r}");

    // Values of the template « Workplace Chat ».
    let id = credential(&a, "microsoftTeamsOAuth2", json!({"access_token": "t"})).await;
    let config = json!({"FLOWISE_CREDENTIAL_ID": id, "teamsType": "chatMessage", "chatMessageActions": "[\"sendMessage\"]",
        "chatChannelIdSendMessage": "ABCDEFG"});
    let args = [
        ("teamId", "team-1"),
        ("chatChannelId", "other"),
        ("messageBody", "<p>{{question}}</p>"),
    ];
    let r = ask(
        &a,
        tool("microsoftTeams", config.clone(), &args),
        "Standup at ten",
    )
    .await;
    assert!(r.contains("sent-1"), "{r}");
    let last = seen.lock().unwrap().last().cloned().unwrap();
    assert_eq!(last.0, "POST /teams/team-1/channels/ABCDEFG/messages");
    let body = last.1["body"]["content"].as_str().unwrap();
    assert!(body.contains("Standup at ten"), "{body}");
    let r = a
        .ok(
            Method::POST,
            "/node-load-method/toolAgentflow",
            json!({"loadMethod": "listToolInputArgs", "inputs": {"toolAgentflowSelectedTool": "microsoftTeams", "toolAgentflowSelectedToolConfig": config}}),
        )
        .await;
    assert!(
        r.to_string().contains("messageBody") && !r.to_string().contains("\"chatChannelId\""),
        "{r}"
    );
}

#[tokio::test]
async fn google_accounts_in_an_agent_and_in_a_tool_node() {
    let (a, seen) = app().await;
    let account = async |kind: &str| credential(&a, kind, json!({"access_token": kind})).await;
    let calendar = account("googleCalendarOAuth2").await;
    let drive = account("googleDriveOAuth2").await;
    let docs = account("googleDocsOAuth2").await;
    let sheets = account("googleSheetsOAuth2").await;

    // Every node keeps its own account.
    let flow = agent(json!({"agentTools": [
        {"agentSelectedTool": "googleCalendarTool", "agentSelectedToolConfig": {"FLOWISE_CREDENTIAL_ID": calendar, "calendarType": "calendar",
            "calendarActions": "[\"clearCalendar\"]", "calendarIdForCalendar": "primary"}},
        {"agentSelectedTool": "googleDriveTool", "agentSelectedToolConfig": {"FLOWISE_CREDENTIAL_ID": drive, "driveType": "folder",
            "folderActions": "[\"listFolderContents\"]", "folderId": "root"}},
        {"agentSelectedTool": "googleDocsTool", "agentSelectedToolConfig": {"FLOWISE_CREDENTIAL_ID": docs,
            "actions": "[\"getTextContent\"]", "documentId": "d1"}},
        {"agentSelectedTool": "googleSheetsTool", "agentSelectedToolConfig": {"FLOWISE_CREDENTIAL_ID": sheets, "sheetsType": "values",
            "valuesActions": "[\"clearValues\"]", "spreadsheetId": "s1", "range": "A1"}}
    ]}));
    for (function, call, token) in [
        (
            "clear_calendar",
            "POST /calendar/v3/calendars/primary/clear",
            "googleCalendarOAuth2",
        ),
        (
            "list_folder_contents",
            "GET /drive/v3/files?",
            "googleDriveOAuth2",
        ),
        (
            "get_text_content",
            "GET /v1/documents/d1",
            "googleDocsOAuth2",
        ),
        (
            "clear_values",
            "POST /v4/spreadsheets/s1/values/A1:clear",
            "googleSheetsOAuth2",
        ),
    ] {
        let r = ask(&a, flow.clone(), &format!("use tool {function} now")).await;
        assert!(!r.contains("OAuth2"), "{r}");
        let last = seen.lock().unwrap().last().cloned().unwrap();
        assert!(last.0.starts_with(call), "{} {r}", last.0);
        assert_eq!(last.2, format!("Bearer {token}"));
    }

    let config = json!({"FLOWISE_CREDENTIAL_ID": sheets, "sheetsType": "values", "valuesActions": "[\"appendValues\"]",
        "spreadsheetId": "s1", "range": "A1", "valueInputOption": "RAW"});
    let args = [("values", "[[\"{{question}}\", 1]]")];
    ask(&a, tool("googleSheetsTool", config, &args), "Ada").await;
    let last = seen.lock().unwrap().last().cloned().unwrap();
    assert_eq!(
        last.0,
        "POST /v4/spreadsheets/s1/values/A1:append?valueInputOption=RAW&insertDataOption=OVERWRITE"
    );
    assert!(
        last.1["values"][0][0].as_str().unwrap().contains("Ada"),
        "{}",
        last.1
    );
}

#[tokio::test]
async fn jira_and_stripe_in_an_agent_and_in_a_tool_node() {
    let (url, seen) = service().await;
    let a = App::owned(&[("STRIPE_API_URL", &url)]).await;
    let basic = json!({"username": "ada@example.com", "accessToken": "very-secret"});
    let basic = credential(&a, "jiraApi", basic).await;
    let personal = json!({"bearerToken": "very-secret"});
    let personal = credential(&a, "jiraApiBearerToken", personal).await;
    let key = credential(&a, "stripeApi", json!({"stripeApiToken": "very-secret"})).await;
    let last = || seen.lock().unwrap().last().cloned().unwrap();

    let flow = agent(json!({"agentTools": [
        {"agentSelectedTool": "jiraTool", "agentSelectedToolConfig": {"FLOWISE_CREDENTIAL_ID": basic, "jiraHost": url, "jiraType": "issues",
            "issueActions": "[\"deleteIssue\"]", "issueKey": "MER-1"}},
        {"agentSelectedTool": "stripeAgentTool", "agentSelectedToolConfig": {"FLOWISE_CREDENTIAL_ID": key,
            "balance": "[\"read\"]", "invoices": "[\"read\",\"update\"]"}}
    ]}));
    for (function, call, token) in [
        (
            "delete_issue",
            "DELETE /rest/api/2/issue/MER-1?deleteSubtasks=false",
            "Basic YWRhQGV4YW1wbGUuY29tOnZlcnktc2VjcmV0",
        ),
        ("retrieve_balance", "GET /v1/balance", "Bearer very-secret"),
        (
            "list_invoices",
            "GET /v1/invoices?limit=10",
            "Bearer very-secret",
        ),
    ] {
        let r = ask(&a, flow.clone(), &format!("use tool {function} now")).await;
        assert!(!r.contains("very-secret"), "{r}");
        assert_eq!((last().0.as_str(), last().2.as_str()), (call, token), "{r}");
    }

    let config = json!({"FLOWISE_CREDENTIAL_ID": personal, "jiraHost": url, "jiraType": "comments",
        "commentActions": "[\"createComment\"]", "commentIssueKey": "MER-1"});
    let r = ask(
        &a,
        tool("jiraTool", config, &[("text", "{{question}}")]),
        "Vu ce matin",
    )
    .await;
    assert!(r.contains("sent-1"), "{r}");
    assert_eq!(last().0, "POST /rest/api/2/issue/MER-1/comment");
    assert_eq!(last().1, json!({"body": "Vu ce matin"}));
    assert_eq!(last().2, "Bearer very-secret");
}

#[tokio::test]
async fn slack_with_a_bot_token_needs_no_program() {
    let (a, seen) = app().await;
    let id = credential(&a, "slackApi", json!({"botToken": "very-secret"})).await;

    let load = async |node: &str, body: Value| {
        a.req(Method::POST, &format!("/node-load-method/{node}"), body)
            .await
    };
    let r = load(
        "slackMCP",
        json!({"loadMethod": "listActions", "inputs": {"FLOWISE_CREDENTIAL_ID": id}}),
    )
    .await;
    assert_eq!(r.json().as_array().unwrap().len(), 8, "{}", r.text);
    assert!(seen.lock().unwrap().is_empty());
    let account = credential(&a, "slackOAuth2", json!({"clientId": "c"})).await;
    for (id, message) in [(account.as_str(), "no token"), ("", "connect a credential")] {
        let r = load(
            "slackMCP",
            json!({"loadMethod": "listActions", "inputs": {"FLOWISE_CREDENTIAL_ID": id}}),
        )
        .await;
        assert!(r.status == 400 && r.text.contains(message), "{}", r.text);
    }
    // A Tool node has one list; an agent keeps its servers apart.
    for (node, there) in [("toolAgentflow", true), ("agentAgentflow", false)] {
        let r = load(node, json!({"loadMethod": "listTools", "inputs": {}})).await;
        assert_eq!(r.text.contains("slackMCP"), there, "{node}");
    }

    // Values of the template « Workplace Chat ».
    let config = json!({"FLOWISE_CREDENTIAL_ID": id, "mcpActions": "[\"slack_post_message\"]"});
    let r = ask(
        &a,
        tool(
            "slackMCP",
            config,
            &[("channel_id", "C1"), ("text", "{{question}}")],
        ),
        "Standup at ten",
    )
    .await;
    assert!(r.contains("1.000001"), "{r}");
    let sent = seen.lock().unwrap().last().cloned().unwrap();
    assert_eq!(sent.0, "POST /chat.postMessage");
    assert_eq!(sent.1, json!({"channel": "C1", "text": "Standup at ten"}));
    assert_eq!(sent.2, "Bearer very-secret");

    let server = json!({"agentSelectedMcpServer": "slackMCP", "agentSelectedMcpServerConfig": {"FLOWISE_CREDENTIAL_ID": id, "mcpActions": ["slack_get_users"]}});
    let r = ask(
        &a,
        agent(json!({"agentMcpServers": [server]})),
        "use tool slack__slack_get_users now",
    )
    .await;
    assert!(r.contains("members"), "{r}");
    assert!(!r.contains("very-secret"));
}

#[tokio::test]
async fn an_imported_agent_gets_its_mcp_servers_list() {
    let a = App::new().await;
    let flow = agent(json!({"agentTools": [
        {"agentSelectedTool": "slackMCP", "agentSelectedToolConfig": {"mcpActions": "[\"slack_get_users\"]"}},
        {"agentSelectedTool": "calculator", "agentSelectedToolConfig": {}}
    ]}));
    let file = json!({"AgentFlowV2": [{"id": "f-1", "name": "Old", "flowData": flow.to_string()}]});
    let r = a.ok(Method::POST, "/export-import/import", file).await;
    assert_eq!(r["movedToMcpServers"], json!(["Old / Agent: slackMCP"]));
    let saved = a.get("/chatflows/f-1").await;
    let data: Value = serde_json::from_str(saved["flowData"].as_str().unwrap()).unwrap();
    let inputs = &data["nodes"][1]["data"]["inputs"];
    assert_eq!(inputs["agentTools"].as_array().unwrap().len(), 1);
    assert_eq!(
        inputs["agentMcpServers"][0]["agentSelectedMcpServerConfig"]["mcpActions"],
        "[\"slack_get_users\"]"
    );
}

//! Microsoft Teams tools: channels, chats and their messages, for a work or school account.

use crate::account::{AccountTool, Action, Arg, Service, body_text, capital, content, kept};
use crate::arg_str;
use crate::outlook::listed;
use reqwest::Method;
use serde_json::{Map, Value, json};
use vibeflow_node_api::NodeError;
use vibeflow_node_api::runtime::ToolCallContext;

pub const TEAMS: &str = "microsoftTeams";
/// Largest page of the chats and of the messages.
const PAGE: usize = 50;

const MAX: Arg = (
    "maxResults",
    "integer",
    "Maximum number of results (default 50, at most 1000)",
    false,
);
const TEAM: Arg = (
    "teamId",
    "string",
    "Identifier of the team (groupId in the link of the team)",
    true,
);
const CHANNEL: Arg = (
    "channelId",
    "string",
    "Identifier given by list_channels, for example 19:...@thread.tacv2",
    true,
);
const CHAT: Arg = (
    "chatId",
    "string",
    "Identifier given by list_chats, for example 19:...@thread.v2",
    true,
);
const USER: Arg = (
    "userId",
    "string",
    "Identifier or address of the person, for example ada@example.com",
    true,
);
const MESSAGE: Arg = ("messageId", "string", "Identifier of the message", true);
const PLACE: Arg = (
    "chatChannelId",
    "string",
    "Identifier of the chat or of the channel",
    true,
);
const PLACE_TEAM: Arg = (
    "teamId",
    "string",
    "Identifier of the team, for a channel only. Empty for a chat.",
    false,
);
const FORMAT: Arg = (
    "contentType",
    "string",
    "text or html. Empty: chosen from the content.",
    false,
);
const REACTION: Arg = (
    "reactionType",
    "string",
    "like (default), heart, laugh, surprised, sad, angry, or an emoji",
    false,
);

const CHANNELS: &[Action] = &[
    Action {
        action: "listChannels",
        function: "list_channels",
        description: "Lists the channels of a team",
        args: &[TEAM, MAX],
    },
    Action {
        action: "getChannel",
        function: "get_channel",
        description: "Reads the name and the description of a channel. Its messages are given by list_messages.",
        args: &[TEAM, CHANNEL],
    },
    Action {
        action: "createChannel",
        function: "create_channel",
        description: "Creates a channel in a team",
        args: &[
            TEAM,
            (
                "displayName",
                "string",
                "Name of the channel, 50 characters at most",
                true,
            ),
            ("description", "string", "Description of the channel", false),
            (
                "membershipType",
                "string",
                "standard (default), private or shared",
                false,
            ),
        ],
    },
    Action {
        action: "updateChannel",
        function: "update_channel",
        description: "Changes the name or the description of a channel",
        args: &[
            TEAM,
            CHANNEL,
            ("displayName", "string", "New name", false),
            ("description", "string", "New description", false),
        ],
    },
    Action {
        action: "deleteChannel",
        function: "delete_channel",
        description: "Deletes a channel with its messages",
        args: &[TEAM, CHANNEL],
    },
    Action {
        action: "archiveChannel",
        function: "archive_channel",
        description: "Archives a channel: it can be read, but no longer written to",
        args: &[TEAM, CHANNEL],
    },
    Action {
        action: "unarchiveChannel",
        function: "unarchive_channel",
        description: "Opens an archived channel again",
        args: &[TEAM, CHANNEL],
    },
    Action {
        action: "listChannelMembers",
        function: "list_channel_members",
        description: "Lists the members of a channel",
        args: &[TEAM, CHANNEL],
    },
    Action {
        action: "addChannelMember",
        function: "add_channel_member",
        description: "Adds a person to a private or shared channel",
        args: &[TEAM, CHANNEL, USER],
    },
    Action {
        action: "removeChannelMember",
        function: "remove_channel_member",
        description: "Removes a person from a private or shared channel",
        args: &[TEAM, CHANNEL, USER],
    },
];

const CHATS: &[Action] = &[
    Action {
        action: "listChats",
        function: "list_chats",
        description: "Lists the chats of the account with their members",
        args: &[MAX],
    },
    Action {
        action: "getChat",
        function: "get_chat",
        description: "Reads the subject and the members of a chat. Its messages are given by list_messages.",
        args: &[CHAT],
    },
    Action {
        action: "createChat",
        function: "create_chat",
        description: "Creates a chat between the account and other persons. A one-on-one chat that exists already is given back.",
        args: &[
            ("chatType", "string", "group (default) or oneOnOne", false),
            ("topic", "string", "Subject, for a group only", false),
            (
                "members",
                "string",
                "Identifiers or addresses of the other persons, separated by commas",
                true,
            ),
        ],
    },
    Action {
        action: "updateChat",
        function: "update_chat",
        description: "Changes the subject of a group chat",
        args: &[
            CHAT,
            (
                "topic",
                "string",
                "New subject, 250 characters at most, without a colon",
                true,
            ),
        ],
    },
    Action {
        action: "deleteChat",
        function: "delete_chat",
        description: "Deletes a chat for everyone. Reserved to the administrators of the organization.",
        args: &[CHAT],
    },
    Action {
        action: "listChatMembers",
        function: "list_chat_members",
        description: "Lists the members of a chat",
        args: &[CHAT],
    },
    Action {
        action: "addChatMember",
        function: "add_chat_member",
        description: "Adds a person to a group chat",
        args: &[CHAT, USER],
    },
    Action {
        action: "removeChatMember",
        function: "remove_chat_member",
        description: "Removes a person from a group chat",
        args: &[CHAT, USER],
    },
    Action {
        action: "pinMessage",
        function: "pin_message",
        description: "Pins a message of a chat",
        args: &[CHAT, MESSAGE],
    },
    Action {
        action: "unpinMessage",
        function: "unpin_message",
        description: "Unpins a message of a chat",
        args: &[CHAT, MESSAGE],
    },
];

const MESSAGES: &[Action] = &[
    Action {
        action: "listMessages",
        function: "list_messages",
        description: "Lists the last messages of a chat or of a channel",
        args: &[PLACE, PLACE_TEAM, MAX],
    },
    Action {
        action: "getMessage",
        function: "get_message",
        description: "Reads a message",
        args: &[PLACE, PLACE_TEAM, MESSAGE],
    },
    Action {
        action: "sendMessage",
        function: "send_message",
        description: "Writes a message in a chat or in a channel",
        args: &[
            PLACE,
            PLACE_TEAM,
            ("messageBody", "string", "Text of the message", true),
            FORMAT,
        ],
    },
    Action {
        action: "updateMessage",
        function: "update_message",
        description: "Replaces the text of a message",
        args: &[
            PLACE,
            PLACE_TEAM,
            MESSAGE,
            ("messageBody", "string", "New text of the message", true),
            FORMAT,
        ],
    },
    Action {
        action: "deleteMessage",
        function: "delete_message",
        description: "Deletes a message",
        args: &[PLACE, PLACE_TEAM, MESSAGE],
    },
    Action {
        action: "replyToMessage",
        function: "reply_to_message",
        description: "Answers a message: in its thread in a channel, with a quote in a chat",
        args: &[
            PLACE,
            PLACE_TEAM,
            MESSAGE,
            ("replyBody", "string", "Text of the answer", true),
            FORMAT,
        ],
    },
    Action {
        action: "setReaction",
        function: "set_reaction",
        description: "Adds a reaction to a message",
        args: &[PLACE, PLACE_TEAM, MESSAGE, REACTION],
    },
    Action {
        action: "unsetReaction",
        function: "unset_reaction",
        description: "Removes the reaction of the account from a message",
        args: &[PLACE, PLACE_TEAM, MESSAGE, REACTION],
    },
    Action {
        action: "getAllMessages",
        function: "get_all_messages",
        description: "Lists the last messages of all the chats of the account, the newest first",
        args: &[MAX],
    },
];

/// Several actions share the inputs of the node.
fn input(action: &str, arg: &str) -> String {
    let user = arg == "userId";
    let suffix = match action {
        "deleteChannel" | "archiveChannel" | "unarchiveChannel" => "DeleteChannel".into(),
        "listChannelMembers" | "addChannelMember" | "removeChannelMember" if user => {
            "ChannelMember".into()
        }
        "listChannelMembers" | "addChannelMember" | "removeChannelMember" => {
            "ChannelMembers".into()
        }
        "listChatMembers" | "addChatMember" | "removeChatMember" if user => "ChatMember".into(),
        "listChatMembers" | "addChatMember" | "removeChatMember" => "ChatMembers".into(),
        "pinMessage" | "unpinMessage" => "PinMessage".into(),
        "replyToMessage" => "ReplyMessage".into(),
        "setReaction" | "unsetReaction" if arg == "reactionType" => "SetReaction".into(),
        "setReaction" | "unsetReaction" => "Reaction".into(),
        a => capital(a),
    };
    format!("{arg}{suffix}")
}

pub(crate) static SERVICE: Service = Service {
    node: TEAMS,
    label: "Microsoft Teams",
    host: "Microsoft Graph",
    base: |env, _| env.graph_api.trim_end_matches('/').to_string(),
    type_input: "teamsType",
    kinds: &[
        ("channel", "channelActions", CHANNELS),
        ("chat", "chatActions", CHATS),
        ("chatMessage", "chatMessageActions", MESSAGES),
    ],
    input,
};

pub(crate) async fn run(
    t: &AccountTool,
    args: &Value,
    ctx: &ToolCallContext,
) -> Result<Value, NodeError> {
    let a = |k: &str| arg_str(args, k).trim().to_string();
    let (team, channel, chat, user, message) = (
        a("teamId"),
        a("channelId"),
        a("chatId"),
        a("userId"),
        a("messageId"),
    );
    let (post, patch, delete) = (Method::POST, Method::PATCH, Method::DELETE);
    let action = t.action.action;
    let channels = ["teams", &team, "channels"];
    let one_channel = ["teams", &team, "channels", &channel];
    match action {
        "listChannels" => {
            let max = t.max_results(args);
            let (rows, more) = t.list(&channels, vec![], max, None, ctx).await?;
            Ok(listed("channels", rows.iter().map(shown_channel), more))
        }
        "getChannel" => Ok(shown_channel(&t.get(&one_channel, &[], ctx).await?)),
        "createChannel" => {
            let kind = one_of(
                t,
                "membershipType",
                &a("membershipType"),
                &["standard", "private", "shared"],
            )?;
            let mut b = json!({"displayName": a("displayName"), "membershipType": kind});
            if !a("description").is_empty() {
                b["description"] = json!(a("description"));
            }
            if kind != "standard" {
                // Such a channel starts with its owner.
                let me = me(t, ctx).await?;
                b["members"] = json!([member(t, &me.0, &["owner"])]);
            }
            let v = t.send(post, &channels, Some(b), ctx).await?;
            Ok(if v.is_null() {
                json!({"displayName": a("displayName"), "created": "in progress"})
            } else {
                shown_channel(&v)
            })
        }
        "updateChannel" => {
            let mut b = Map::new();
            for k in ["displayName", "description"] {
                if !a(k).is_empty() {
                    b.insert(k.into(), json!(a(k)));
                }
            }
            if b.is_empty() {
                return Err(t.error("give a name or a description"));
            }
            t.send(patch, &one_channel, Some(b.into()), ctx).await?;
            Ok(json!({"id": channel, "updated": true}))
        }
        "deleteChannel" => {
            t.send(delete, &one_channel, None, ctx).await?;
            Ok(json!({"id": channel, "deleted": true}))
        }
        "archiveChannel" | "unarchiveChannel" => {
            let verb = action.trim_end_matches("Channel");
            let path = ["teams", &team, "channels", &channel, verb];
            t.send(post, &path, None, ctx).await?;
            // The service does it a little later.
            Ok(json!({"id": channel, "accepted": verb}))
        }
        "listChats" => {
            let max = t.max_results(args);
            let query = vec![("$expand", "members".to_string())];
            let (rows, more) = t
                .list(&["me", "chats"], query, max, Some(PAGE), ctx)
                .await?;
            Ok(listed("chats", rows.iter().map(shown_chat), more))
        }
        "getChat" => {
            let query = [("$expand", "members".to_string())];
            Ok(shown_chat(&t.get(&["chats", &chat], &query, ctx).await?))
        }
        "createChat" => create_chat(t, args, ctx).await,
        "updateChat" => {
            let b = json!({"topic": a("topic")});
            t.send(patch, &["chats", &chat], Some(b), ctx).await?;
            Ok(json!({"id": chat, "topic": a("topic")}))
        }
        "deleteChat" => {
            t.send(delete, &["chats", &chat], None, ctx).await?;
            Ok(json!({"id": chat, "deleted": true}))
        }
        "listChannelMembers"
        | "addChannelMember"
        | "removeChannelMember"
        | "listChatMembers"
        | "addChatMember"
        | "removeChatMember" => {
            let mut path: Vec<&str> = if action.contains("Channel") {
                one_channel.to_vec()
            } else {
                vec!["chats", &chat]
            };
            path.push("members");
            if action.starts_with("add") {
                let roles: &[&str] = if action == "addChannelMember" {
                    &[]
                } else {
                    &[role(&user)]
                };
                t.send(post, &path, Some(member(t, &user, roles)), ctx)
                    .await?;
                return Ok(json!({"userId": user, "added": true}));
            }
            let (rows, more) = t.list(&path, vec![], 1000, None, ctx).await?;
            if action.starts_with("list") {
                return Ok(listed("members", rows.iter().map(shown_member), more));
            }
            // A member has another identifier in every channel and chat.
            let found = rows.iter().find(|m| {
                ["userId", "email", "id"].iter().any(|k| {
                    m[*k]
                        .as_str()
                        .is_some_and(|v| v.eq_ignore_ascii_case(&user))
                })
            });
            let Some(id) = found.and_then(|m| m["id"].as_str()) else {
                return Err(t.error(format!("{user} is not a member")));
            };
            path.push(id);
            t.send(delete, &path, None, ctx).await?;
            Ok(json!({"userId": user, "removed": true}))
        }
        "pinMessage" => {
            let link = format!(
                "{}/chats/{}/messages/{}",
                t.base,
                part(&chat),
                part(&message)
            );
            let b = json!({"message@odata.bind": link});
            let path = ["chats", &chat, "pinnedMessages"];
            t.send(post, &path, Some(b), ctx).await?;
            Ok(json!({"messageId": message, "pinned": true}))
        }
        "unpinMessage" => {
            let path = ["chats", &chat, "pinnedMessages"];
            let query = vec![("$expand", "message".to_string())];
            let (rows, _) = t.list(&path, query, 1000, None, ctx).await?;
            let found = rows
                .iter()
                .find(|p| p["message"]["id"] == message || p["id"] == message);
            let Some(id) = found.and_then(|p| p["id"].as_str()) else {
                return Err(t.error("this message is not pinned"));
            };
            let path = ["chats", &chat, "pinnedMessages", id];
            t.send(delete, &path, None, ctx).await?;
            Ok(json!({"messageId": message, "pinned": false}))
        }
        "getAllMessages" => all_messages(t, t.max_results(args), ctx).await,
        _ => on_messages(t, args, ctx).await,
    }
}

/// Messages of a chat, or of a channel when there is a team.
async fn on_messages(
    t: &AccountTool,
    args: &Value,
    ctx: &ToolCallContext,
) -> Result<Value, NodeError> {
    let a = |k: &str| arg_str(args, k).trim().to_string();
    let (team, place, message) = (a("teamId"), a("chatChannelId"), a("messageId"));
    let (post, patch) = (Method::POST, Method::PATCH);
    let mut path = if team.is_empty() {
        vec!["chats", &place, "messages"]
    } else {
        vec!["teams", &team, "channels", &place, "messages"]
    };
    let text = |k: &str| {
        let mut c = content(&arg_str(args, k));
        if !a("contentType").is_empty() {
            c["contentType"] = json!(one_of(
                t,
                "contentType",
                &a("contentType"),
                &["text", "html"]
            )?);
        }
        Ok::<_, NodeError>(json!({"body": c}))
    };
    match t.action.action {
        "listMessages" => {
            let max = t.max_results(args);
            let (rows, more) = t.list(&path, vec![], max, Some(PAGE), ctx).await?;
            Ok(listed("messages", rows.iter().map(shown_message), more))
        }
        "getMessage" => {
            path.push(&message);
            Ok(shown_message(&t.get(&path, &[], ctx).await?))
        }
        "sendMessage" => {
            let v = t.send(post, &path, Some(text("messageBody")?), ctx).await?;
            Ok(shown_message(&v))
        }
        "updateMessage" => {
            path.push(&message);
            t.send(patch, &path, Some(text("messageBody")?), ctx)
                .await?;
            Ok(json!({"id": message, "updated": true}))
        }
        "replyToMessage" => {
            let reply = text("replyBody")?;
            let v = if team.is_empty() {
                // A chat has no threads: Teams quotes the message.
                path.push("replyWithQuote");
                let b = json!({"messageIds": [message], "replyMessage": reply});
                t.send(post, &path, Some(b), ctx).await?
            } else {
                path.extend([message.as_str(), "replies"]);
                t.send(post, &path, Some(reply), ctx).await?
            };
            Ok(shown_message(&v))
        }
        "deleteMessage" => {
            let me;
            if team.is_empty() {
                // This action only exists under the address of the person.
                me = self::me(t, ctx).await?.0;
                path.splice(0..0, ["users", me.as_str()]);
            }
            path.extend([message.as_str(), "softDelete"]);
            t.send(post, &path, None, ctx).await?;
            Ok(json!({"id": message, "deleted": true}))
        }
        verb => {
            let b = json!({"reactionType": reaction(&a("reactionType")).map_err(|m| t.error(m))?});
            path.extend([message.as_str(), verb]);
            t.send(post, &path, Some(b), ctx).await?;
            Ok(json!({"id": message, "reaction": verb == "setReaction"}))
        }
    }
}

/// Microsoft gives this list to applications only, not to a connected account: it is built from
/// the chats, the most recent first.
async fn all_messages(
    t: &AccountTool,
    max: usize,
    ctx: &ToolCallContext,
) -> Result<Value, NodeError> {
    let query = vec![
        ("$expand", "lastMessagePreview".to_string()),
        (
            "$orderby",
            "lastMessagePreview/createdDateTime desc".to_string(),
        ),
    ];
    let (chats, mut more) = t
        .list(&["me", "chats"], query, PAGE, Some(PAGE), ctx)
        .await?;
    let date = |m: &Value| m["createdDateTime"].as_str().unwrap_or("").to_string();
    let mut rows: Vec<Value> = vec![];
    for c in &chats {
        // The other chats are older than everything kept.
        let last = date(&c["lastMessagePreview"]);
        if rows.len() >= max && rows.last().is_some_and(|m| date(m) >= last) {
            more = true;
            break;
        }
        let Some(id) = c["id"].as_str() else { continue };
        let path = ["chats", id, "messages"];
        let (found, rest) = t.list(&path, vec![], max, Some(PAGE), ctx).await?;
        rows.extend(found.into_iter().map(|mut m| {
            m["chatId"] = json!(id);
            m
        }));
        rows.sort_by_key(|m| std::cmp::Reverse(date(m)));
        more |= rest || rows.len() > max;
        rows.truncate(max);
    }
    let mut v = listed("messages", rows.iter().map(shown_message), more);
    v["source"] = json!("chats");
    Ok(v)
}

async fn create_chat(
    t: &AccountTool,
    args: &Value,
    ctx: &ToolCallContext,
) -> Result<Value, NodeError> {
    let a = |k: &str| arg_str(args, k).trim().to_string();
    let kind = one_of(t, "chatType", &a("chatType"), &["group", "oneOnOne"])?;
    let (id, name) = me(t, ctx).await?;
    // The account is always a member of the chat it creates.
    let mut people = vec![id.clone()];
    for p in arg_str(args, "members").split([',', ';']).map(str::trim) {
        let same = |q: &String| q.eq_ignore_ascii_case(p);
        if !p.is_empty() && !same(&name) && !people.iter().any(same) {
            people.push(p.into());
        }
    }
    if people.len() < 2 {
        return Err(t.error("give at least one other person"));
    }
    if kind == "oneOnOne" && people.len() != 2 {
        return Err(t.error("a one-on-one chat has one other person"));
    }
    let members: Vec<Value> = people.iter().map(|p| member(t, p, &[role(p)])).collect();
    let mut b = json!({"chatType": kind, "members": members});
    if kind == "group" && !a("topic").is_empty() {
        b["topic"] = json!(a("topic"));
    }
    Ok(shown_chat(
        &t.send(Method::POST, &["chats"], Some(b), ctx).await?,
    ))
}

/// Identifier and address of the connected account.
async fn me(t: &AccountTool, ctx: &ToolCallContext) -> Result<(String, String), NodeError> {
    let query = [("$select", "id,userPrincipalName".to_string())];
    let v = t.get(&["me"], &query, ctx).await?;
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    if s("id").is_empty() {
        return Err(t.error("Microsoft Graph did not give the identifier of the account"));
    }
    Ok((s("id"), s("userPrincipalName")))
}

/// The first value is the default.
fn one_of(
    t: &AccountTool,
    name: &str,
    v: &str,
    allowed: &[&'static str],
) -> Result<&'static str, NodeError> {
    if v.is_empty() {
        return Ok(allowed[0]);
    }
    allowed
        .iter()
        .find(|a| a.eq_ignore_ascii_case(v))
        .copied()
        .ok_or_else(|| t.error(format!("{name} is one of: {}", allowed.join(", "))))
}

/// Value written in the address of a resource, inside the body of a request.
fn part(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' | b':' | b'@' | b'.' | b'-' | b'_' => {
                (b as char).to_string()
            }
            b => format!("%{b:02X}"),
        })
        .collect()
}

/// Role in a chat: only the guests of the organization have another one.
fn role(user: &str) -> &'static str {
    if user.to_uppercase().contains("#EXT#") {
        "guest"
    } else {
        "owner"
    }
}

fn member(t: &AccountTool, user: &str, roles: &[&str]) -> Value {
    json!({
        "@odata.type": "#microsoft.graph.aadUserConversationMember",
        "roles": roles,
        // An apostrophe is doubled: the address O'Brien@example.com exists.
        "user@odata.bind": format!("{}/users('{}')", t.base, part(user).replace("%27", "''")),
    })
}

fn reaction(name: &str) -> Result<String, String> {
    Ok(match name.to_lowercase().as_str() {
        "" | "like" => "👍",
        "heart" => "❤️",
        "laugh" => "😆",
        "surprised" => "😮",
        "sad" => "😢",
        "angry" => "😡",
        s if !s.is_ascii() => return Ok(name.into()),
        s => {
            return Err(format!(
                "'{s}' is not a reaction: like, heart, laugh, surprised, sad, angry, or an emoji"
            ));
        }
    }
    .into())
}

fn shown_channel(c: &Value) -> Value {
    let mut v = json!({
        "id": c["id"], "displayName": c["displayName"], "description": c["description"],
        "membershipType": c["membershipType"], "webUrl": c["webUrl"],
    });
    if c["isArchived"] == true {
        v["isArchived"] = json!(true);
    }
    kept(v)
}

fn shown_member(m: &Value) -> Value {
    kept(json!({
        "userId": m["userId"], "displayName": m["displayName"], "email": m["email"], "roles": m["roles"],
    }))
}

fn shown_chat(c: &Value) -> Value {
    let members: Vec<Value> = c["members"]
        .as_array()
        .into_iter()
        .flatten()
        .map(shown_member)
        .collect();
    kept(json!({
        "id": c["id"], "topic": c["topic"], "chatType": c["chatType"], "members": members,
        "lastUpdatedDateTime": c["lastUpdatedDateTime"], "webUrl": c["webUrl"],
    }))
}

/// What a reader sees of a message.
fn shown_message(m: &Value) -> Value {
    let from = ["user", "application", "device"]
        .iter()
        .map(|k| &m["from"][*k])
        .find(|v| v.is_object())
        .cloned()
        .unwrap_or_default();
    let list = |k: &str| m[k].as_array().cloned().unwrap_or_default();
    let files: Vec<Value> = list("attachments")
        .iter()
        .map(|f| f["name"].clone())
        .filter(|n| !n.is_null())
        .collect();
    let reactions: Vec<Value> = list("reactions")
        .iter()
        .map(|r| r["reactionType"].clone())
        .collect();
    let mut v = json!({
        "id": m["id"], "chatId": m["chatId"], "replyToId": m["replyToId"], "from": from["displayName"], "fromId": from["id"],
        "createdDateTime": m["createdDateTime"], "subject": m["subject"], "body": body_text(&m["body"]),
        "attachments": files, "reactions": reactions, "deletedDateTime": m["deletedDateTime"], "webUrl": m["webUrl"],
    });
    if m["importance"].as_str().is_some_and(|i| i != "normal") {
        v["importance"] = m["importance"].clone();
    }
    // Someone joined, the subject changed...
    if m["messageType"].as_str().is_some_and(|k| k != "message") {
        v["type"] = m["messageType"].clone();
    }
    kept(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reactions_and_parts_of_addresses() {
        assert_eq!(reaction("").unwrap(), "👍");
        assert_eq!(reaction("Angry").unwrap(), "😡");
        assert_eq!(reaction("🎉").unwrap(), "🎉");
        assert!(reaction("applause").is_err());
        assert_eq!(part("19:a_b@thread.v2"), "19:a_b@thread.v2");
        assert_eq!(part("a/../b?c"), "a%2F..%2Fb%3Fc");
        assert_eq!(role("ada_x.y#EXT#@z.com"), "guest");
    }
}

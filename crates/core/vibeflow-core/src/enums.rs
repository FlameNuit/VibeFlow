//! Enumerations stored as text in the database (`PERSISTANCE_BASE_DONNEES.md` §5).
//! Their serialized values are part of the database and API contracts.

use serde::{Deserialize, Serialize};
use std::fmt;

macro_rules! text_enum {
    ($(#[$m:meta])* $name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum $name {
            $(#[serde(rename = $text)] $variant),+
        }
        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];
            pub fn as_str(&self) -> &'static str {
                match self { $($name::$variant => $text),+ }
            }
            pub fn parse(s: &str) -> Option<Self> {
                match s { $($text => Some($name::$variant),)+ _ => None }
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(self.as_str()) }
        }
    };
}

text_enum!(
    /// `chat_flow.type`. VibeFlow only lists and executes `AGENTFLOW` (E2, E3, E4); the other
    /// values are kept so that an imported Flowise database stays readable.
    ChatflowType {
        Chatflow => "CHATFLOW",
        MultiAgent => "MULTIAGENT",
        Assistant => "ASSISTANT",
        Agentflow => "AGENTFLOW",
    }
);

text_enum!(
    /// `chat_message.role`.
    MessageType { ApiMessage => "apiMessage", UserMessage => "userMessage" }
);

text_enum!(
    /// `chat_message.chatType`. `CHATBOT` is a VibeFlow extension (fiche 29 §7.2).
    ChatType {
        Internal => "INTERNAL",
        External => "EXTERNAL",
        Evaluation => "EVALUATION",
        Mcp => "MCP",
        Scheduled => "SCHEDULED",
        Webhook => "WEBHOOK",
        Chatbot => "CHATBOT",
    }
);

text_enum!(
    /// `chat_message_feedback.rating`.
    RatingType { ThumbsUp => "THUMBS_UP", ThumbsDown => "THUMBS_DOWN" }
);

text_enum!(
    /// `execution.state`.
    ExecutionState {
        InProgress => "INPROGRESS",
        Finished => "FINISHED",
        Error => "ERROR",
        Terminated => "TERMINATED",
        Timeout => "TIMEOUT",
        Stopped => "STOPPED",
    }
);

text_enum!(
    /// `document_store.status`.
    DocumentStoreStatus {
        Empty => "EMPTY",
        Sync => "SYNC",
        Syncing => "SYNCING",
        Stale => "STALE",
        New => "NEW",
        Upserting => "UPSERTING",
        Upserted => "UPSERTED",
    }
);

text_enum!(
    /// `user.status`.
    UserStatus { Active => "active", Invited => "invited", Unverified => "unverified", Deleted => "deleted" }
);

text_enum!(
    /// `organization_user.status`, `workspace_user.status`.
    MembershipStatus { Active => "active", Disable => "disable", Invited => "invited" }
);

text_enum!(
    /// `schedule_trigger_log.status`.
    ScheduleTriggerStatus {
        Queued => "QUEUED",
        Running => "RUNNING",
        Succeeded => "SUCCEEDED",
        Failed => "FAILED",
        Skipped => "SKIPPED",
    }
);

text_enum!(
    /// Platform reported by `GET /api/v1/settings` (`AUTHENTIFICATION_AUTORISATION.md` §1).
    /// VibeFlow exposes its organisation features natively (licence rule R4): the self-hosted
    /// edition reports `enterprise` so that the UI shows every feature.
    PlatformType { OpenSource => "open source", Enterprise => "enterprise", Cloud => "cloud" }
);

impl ExecutionState {
    /// Priority used to compute the final state of an execution (`MOTEUR_EXECUTION_AGENTFLOW_V2.md` §3):
    /// TERMINATED > ERROR > STOPPED > FINISHED.
    pub fn priority(&self) -> u8 {
        match self {
            ExecutionState::Terminated => 4,
            ExecutionState::Error => 3,
            ExecutionState::Stopped => 2,
            ExecutionState::Finished => 1,
            _ => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_text() {
        for v in ChatType::ALL {
            assert_eq!(ChatType::parse(v.as_str()), Some(*v));
        }
        assert_eq!(
            serde_json::to_string(&ExecutionState::InProgress).unwrap(),
            "\"INPROGRESS\""
        );
        assert_eq!(PlatformType::OpenSource.as_str(), "open source");
    }
}

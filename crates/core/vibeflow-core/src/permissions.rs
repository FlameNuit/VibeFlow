//! RBAC permission catalogue (`AUTHENTIFICATION_AUTORISATION.md` §8) with the VibeFlow additions
//! (`chatbot:*`, `skills:manage`, `notes:*` — `BACKEND_RUST.md` §8.1).
//!
//! Shared by the server (checks) and the UI (menu filtering, role editor, API key dialog).

use serde::Serialize;

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Permission {
    pub key: &'static str,
    pub value: &'static str,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct PermissionCategory {
    pub category: &'static str,
    pub permissions: &'static [Permission],
}

macro_rules! perms {
    ($($k:literal => $v:literal),* $(,)?) => { &[$(Permission { key: $k, value: $v }),*] };
}

pub const CATALOGUE: &[PermissionCategory] = &[
    PermissionCategory {
        category: "chatbot",
        permissions: perms!["chatbot:view" => "View", "chatbot:use" => "Use", "chatbot:manage-spaces" => "Manage Workspaces"],
    },
    PermissionCategory {
        category: "agentflows",
        permissions: perms![
            "agentflows:view" => "View", "agentflows:create" => "Create", "agentflows:update" => "Update",
            "agentflows:duplicate" => "Duplicate", "agentflows:delete" => "Delete", "agentflows:export" => "Export",
            "agentflows:import" => "Import", "agentflows:config" => "Edit Configuration", "agentflows:domains" => "Allowed Domains",
        ],
    },
    PermissionCategory {
        category: "tools",
        permissions: perms![
            "tools:view" => "View", "tools:create" => "Create", "tools:update" => "Update",
            "tools:delete" => "Delete", "tools:export" => "Export", "skills:manage" => "Manage Skills",
        ],
    },
    PermissionCategory {
        category: "credentials",
        permissions: perms![
            "credentials:view" => "View", "credentials:create" => "Create", "credentials:update" => "Update",
            "credentials:delete" => "Delete", "credentials:share" => "Share",
        ],
    },
    PermissionCategory {
        category: "variables",
        permissions: perms!["variables:view" => "View", "variables:create" => "Create", "variables:update" => "Update", "variables:delete" => "Delete"],
    },
    PermissionCategory {
        category: "apikeys",
        permissions: perms!["apikeys:view" => "View", "apikeys:create" => "Create", "apikeys:update" => "Update", "apikeys:delete" => "Delete"],
    },
    PermissionCategory {
        category: "documentStores",
        permissions: perms![
            "documentStores:view" => "View", "documentStores:create" => "Create", "documentStores:update" => "Update",
            "documentStores:delete" => "Delete Document Store", "documentStores:add-loader" => "Add Document Loader",
            "documentStores:delete-loader" => "Delete Document Loader",
            "documentStores:preview-process" => "Preview & Process Document Chunks",
            "documentStores:upsert-config" => "Upsert Config",
        ],
    },
    PermissionCategory {
        category: "notes",
        permissions: perms!["notes:view" => "View", "notes:edit" => "Edit"],
    },
    PermissionCategory {
        category: "datasets",
        permissions: perms!["datasets:view" => "View", "datasets:create" => "Create", "datasets:update" => "Update", "datasets:delete" => "Delete"],
    },
    PermissionCategory {
        category: "executions",
        permissions: perms!["executions:view" => "View", "executions:update" => "Update", "executions:delete" => "Delete"],
    },
    PermissionCategory {
        category: "evaluators",
        permissions: perms!["evaluators:view" => "View", "evaluators:create" => "Create", "evaluators:update" => "Update", "evaluators:delete" => "Delete"],
    },
    PermissionCategory {
        category: "evaluations",
        permissions: perms![
            "evaluations:view" => "View", "evaluations:create" => "Create", "evaluations:update" => "Update",
            "evaluations:delete" => "Delete", "evaluations:run" => "Run Again",
        ],
    },
    PermissionCategory {
        category: "templates",
        permissions: perms![
            "templates:marketplace" => "View Marketplace Templates", "templates:custom" => "View Custom Templates",
            "templates:custom-delete" => "Delete Custom Template", "templates:toolexport" => "Export Tool as Template",
            "templates:flowexport" => "Export Flow as Template", "templates:custom-share" => "Share Custom Templates",
        ],
    },
    PermissionCategory {
        category: "workspace",
        permissions: perms![
            "workspace:view" => "View", "workspace:create" => "Create", "workspace:update" => "Update",
            "workspace:add-user" => "Add User", "workspace:unlink-user" => "Remove User", "workspace:delete" => "Delete",
            "workspace:export" => "Export Data within Workspace", "workspace:import" => "Import Data within Workspace",
        ],
    },
    PermissionCategory {
        category: "admin",
        permissions: perms!["users:manage" => "Manage Users", "roles:manage" => "Manage Roles", "sso:manage" => "Manage SSO"],
    },
    PermissionCategory {
        category: "logs",
        permissions: perms!["logs:view" => "View Logs"],
    },
    PermissionCategory {
        category: "loginActivity",
        permissions: perms!["loginActivity:view" => "View Login Activity"],
    },
];

/// All permission keys (used for the owner role and API keys created with full access).
pub fn all_keys() -> Vec<&'static str> {
    CATALOGUE
        .iter()
        .flat_map(|c| c.permissions.iter().map(|p| p.key))
        .collect()
}

/// Permission that reaches beyond one workspace. The general roles never give them: they are
/// given by the owner of the organization, or by a role made on purpose.
pub fn is_administrative(key: &str) -> bool {
    matches!(
        key,
        "users:manage" | "roles:manage" | "sso:manage" | "logs:view" | "loginActivity:view"
    ) || (key.starts_with("workspace:") && !matches!(key, "workspace:export" | "workspace:import"))
}

/// `checkAnyPermission('a,b,c')`: true when at least one id of the comma separated list is granted.
pub fn has_any(granted: &[String], required_csv: &str) -> bool {
    required_csv
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .any(|p| granted.iter().any(|g| g == p))
}

/// Feature flags reported to the UI (`features` of the logged-in user). VibeFlow implements the
/// organisation features natively (licence rule R4), so all of them are enabled.
pub const FEATURE_FLAGS: &[&str] = &[
    "feat:datasets",
    "feat:evaluations",
    "feat:evaluators",
    "feat:files",
    "feat:login-activity",
    "feat:users",
    "feat:workspaces",
    "feat:logs",
    "feat:roles",
    "feat:sso-config",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_permission() {
        let g = vec!["tools:view".to_string()];
        assert!(has_any(&g, "templates:marketplace, tools:view"));
        assert!(!has_any(&g, "tools:create"));
        assert!(all_keys().contains(&"agentflows:view"));
        assert!(all_keys().contains(&"chatbot:view"));
    }
}

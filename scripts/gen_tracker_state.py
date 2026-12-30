#!/usr/bin/env python3
"""Écrit scripts/tracker_state.json : l'état réel de chaque entrée de la matrice, avec sa preuve.

Modifier les tables ci-dessous, puis :
    python scripts/gen_tracker_state.py && python scripts/gen_tracker.py

Règle : « Validée » exige un test automatisé réussi ou une vérification consignée dans docs/TESTING.md.
"""
import json
import pathlib

OUT = pathlib.Path(__file__).resolve().parent / "tracker_state.json"
API = "vibeflow-api/tests/api/main.rs::"
API_P = "vibeflow-api/tests/api/"
HYB = API_P + "hybrid::"
ENG = "vibeflow-engine::tests::"
QUEUE = "vibeflow-queue::tests::"
TOOL = "vibeflow-tools-native::tests::"
WEB = "docs/TESTING.md (navigateur)"

# --- vérifié -------------------------------------------------------------------------------------
VALID = {
    "V2-TOOLS": "vibeflow-tool-runtime::tests::*, " + API + "custom_tool_in_rust_and_custom_function, " + TOOL + "code_is_read_and_changed_by_symbol",
    "V2-BROWSER": "vibeflow-browser::tests::*, " + TOOL + "agents_test_a_page_in_the_integrated_browser",
    "V2-FILES": API_P + "panel::files_of_the_workspace_are_shown, vibeflow-rag::preview::tests::*",
    "V2-TASKS": API_P + "panel::an_agent_keeps_the_list_of_its_tasks",
    "V2-FOLDERS": API_P + "panel::workflows_are_classified_in_folders",
    "F-03-10": API + "agentflow_crud_and_prediction",
    "F-08-01": API + "credentials_are_never_returned_in_clear",
    "F-08-02": API + "credentials_are_never_returned_in_clear",
    "F-22-02": ENG + "abort_terminates",
    "F-27-01": "vibeflow-api::triggers::tests::visual_picker_to_cron",
    "F-27-02": API + "schedule_runs_when_due",
    "F-27-03": API + "schedule_runs_when_due",
    "F-21-03": API + "account_session_and_gateway",
    "F-27-06": API + "webhook_validates_and_runs",
    "F-28-01": API + "account_session_and_gateway",
    "F-28-02": API + "account_session_and_gateway",
    "F-28-03": API + "account_session_and_gateway",
    "F-29-06": API + "chatbot_conversation_retry_and_cancel",
    "F-29-10": API + "chatbot_conversation_retry_and_cancel",
    "F-29-12": API + "chatbot_conversation_retry_and_cancel",
    "F-30-04": "vibeflow-api::skills::tests::*",
    "F-31-03": API + "notes_conflict_and_trash",
    "F-31-07": API + "notes_conflict_and_trash",
    "F-31-08": "vibeflow-api::notes::tests::search_in_names_and_content",
    "F-12-01": API_P + "evaluations::datasets_are_imported_ordered_and_dated",
    "F-12-02": API_P + "evaluations::datasets_are_imported_ordered_and_dated",
    "F-12-03": API_P + "evaluations::datasets_are_imported_ordered_and_dated",
    "F-12-04": API_P + "evaluations::datasets_are_imported_ordered_and_dated",
    "F-12-05": API_P + "evaluations::datasets_are_imported_ordered_and_dated",
    "F-12-06": API_P + "evaluations::datasets_are_imported_ordered_and_dated",
    "F-12-07": API_P + "evaluations::datasets_are_imported_ordered_and_dated",
    "F-12-08": API_P + "evaluations::datasets_are_imported_ordered_and_dated",
    "F-12-09": API_P + "evaluations::datasets_are_imported_ordered_and_dated",
    "F-13-01": API_P + "evaluations::evaluators_keep_the_fields_of_their_type",
    "F-13-02": API_P + "evaluations::evaluators_keep_the_fields_of_their_type",
    "F-13-03": API_P + "evaluations::evaluators_keep_the_fields_of_their_type",
    "F-13-04": API_P + "evaluations::evaluators_keep_the_fields_of_their_type",
    "F-14-01": API_P + "evaluations::an_evaluation_runs_every_row_on_every_flow",
    "F-14-02": API_P + "evaluations::an_evaluation_runs_every_row_on_every_flow",
    "F-14-03": API_P + "evaluations::an_evaluation_runs_every_row_on_every_flow",
    "F-14-04": API_P + "evaluations::an_evaluation_runs_every_row_on_every_flow",
    "F-14-05": API_P + "evaluations::an_evaluation_runs_every_row_on_every_flow",
    "F-14-06": API_P + "evaluations::an_evaluation_runs_every_row_on_every_flow",
    "F-14-07": API_P + "evaluations::an_evaluation_runs_every_row_on_every_flow",
    "F-29-08": API_P + "stt::each_provider_is_spoken_to_in_its_format",
    "F-29-11": API + "chatbot_retry_as_a_new_branch",
    "F-23-01": API_P + "messages::only_the_parameters_turned_on_are_overridden",
    "F-23-02": API_P + "messages::the_settings_have_their_own_permission",
    "F-24-05": API_P + "messages::the_widget_is_accepted_from_the_allowed_sites",
    "X-CA-RL-1": API_P + "messages::calls_over_the_limit_are_refused",
    "X-CA-RL-2": API_P + "messages::calls_over_the_limit_are_refused",
    "F-22-03": API_P + "messages::messages_are_filtered_rated_exported_and_deleted",
    "F-25-01": API_P + "messages::messages_are_filtered_rated_exported_and_deleted",
    "F-25-02": API_P + "messages::messages_are_filtered_rated_exported_and_deleted",
    "F-25-04": API_P + "messages::messages_are_filtered_rated_exported_and_deleted",
    "F-25-05": API_P + "messages::messages_are_filtered_rated_exported_and_deleted",
    "F-25-06": API_P + "messages::messages_are_filtered_rated_exported_and_deleted",
    "F-25-08": API_P + "messages::messages_are_filtered_rated_exported_and_deleted",
    "F-25-09": API_P + "messages::messages_are_filtered_rated_exported_and_deleted",
    "F-23-03": API_P + "followups::questions_follow_the_answer",
    "F-23-04": API_P + "tts::answers_are_read_aloud",
    "F-23-06": API_P + "tts::voices_tests_and_aborts",
    "X-CA-MET-1": API_P + "observe::metrics_count_the_requests_and_the_runs",
    "X-CA-MET-2": API_P + "observe::metrics_count_the_requests_and_the_runs",
    "X-CA-API-2": API + "account_session_and_gateway",
    "X-CA-API-5": API + "agentflow_crud_and_prediction",
    "X-CA-AUTH-1": API + "account_session_and_gateway",
    "X-CA-AUTH-2": API + "account_session_and_gateway",
    "X-CA-AUTH-8": "vibeflow-auth::tests::password_policy",
    "X-CA-SEC-2": API + "credentials_are_never_returned_in_clear",
    "X-CA-SEC-3": API + "credentials_are_never_returned_in_clear",
    "X-CA-SEC-5": "vibeflow-crypto::tests::key_files_are_persistent",
    "X-CA-CFG-2": "vibeflow-config::tests::aliases_and_cors",
    "X-CA-CFG-4": "vibeflow-config::tests::invalid_values_name_the_variable",
    "X-CA-CF-3": "vibeflow-api::predict::tests::override_is_denied_by_default_and_filtered",
    "X-CA-AF-1": ENG + "start_llm_streams_and_finishes",
    "X-CA-AF-2": ENG + "condition_else_branch_runs",
    "X-CA-AF-3": ENG + "join_waits_for_both_branches",
    "X-CA-AF-4": ENG + "loop_stops_at_max_count",
    "X-CA-AF-5": ENG + "human_input_stops_then_resumes",
    "X-CA-AF-6": ENG + "iteration_runs_children_per_item",
    "X-CA-AF-7": ENG + "persistent_state_is_reused",
    "X-CA-AF-8": ENG + "webhook_flow_refuses_prediction",
    "X-CA-AF-9": ENG + "abort_terminates",
    "X-CA-TOOL-2": API_P + "mail::an_imported_agent_gets_its_mcp_servers_list",
    "X-CA-TOOL-3": TOOL + "write_read_edit_delete, writes_stay_inside_the_workspace",
    "X-CA-TOOL-4": TOOL + "ambiguous_replace_is_refused",
    "X-CA-TOOL-5": TOOL + "ls_and_grep",
    "X-CA-TOOL-6": TOOL + "bash_timeout_and_cancel",
    "X-CA-TOOL-7": TOOL + "git_allow_list",
    "X-CA-STORE-4": "vibeflow-flow-model::agentflow::tests::remove_iteration_children",
    "F-07-05": API + "custom_mcp_server_used_by_an_agent",
    "F-07-06": API + "custom_mcp_server_used_by_an_agent",
    "F-07-07": API + "custom_mcp_server_used_by_an_agent",
    "F-07-08": API + "agentflow_published_as_an_mcp_server",
    "F-23-05": API + "agentflow_published_as_an_mcp_server",
    "F-11-01": API + "document_store_from_the_loader_to_the_agent",
    "F-11-03": API + "document_store_from_the_loader_to_the_agent",
    "F-11-04": API + "document_store_files_and_ingestion_api",
    "F-11-05": API + "document_store_files_and_ingestion_api",
    "F-11-06": API + "document_store_from_the_loader_to_the_agent",
    "F-03-09": API_P + "runs::an_agentflow_is_generated_then_saved_and_run, runs::generated_agents_receive_their_tools",
    "F-08-03": API_P + "connections::reveal_shows_the_address_and_never_the_secrets",
    "F-08-05": API_P + "connections::oauth2_authorization_renewal_and_use",
    "F-15-01": API_P + "connections::sign_in_with_an_identity_provider",
    "F-15-02": API_P + "connections::sign_in_with_an_identity_provider",
    "F-15-03": API_P + "connections::sign_in_with_an_identity_provider",
    "F-15-04": API_P + "connections::sign_in_with_an_identity_provider",
    "F-21-04": API_P + "accounts::forgotten_password_verification_and_change_of_address",
    "F-22-04": API_P + "runs::contacts_are_kept_with_their_messages",
    "F-22-08": API_P + "runs::uploaded_files_follow_the_conversation",
    "X-CA-ST-1": API_P + "runs::uploaded_files_follow_the_conversation",
    "X-CA-CF-8": API_P + "runs::documents_are_read_and_stay_known · runs::workbooks_and_presentations_in_a_chat",
    "F-29-07": API_P + "runs::the_chatbot_accepts_images",
    "F-25-10": API_P + "runs::contacts_are_kept_with_their_messages",
    "F-25-11": API_P + "runs::contacts_are_kept_with_their_messages",
    "F-28-04": API_P + "connections::sign_in_with_an_identity_provider",
    "F-28-05": API_P + "connections::sign_in_with_an_identity_provider",
    "F-28-06": API_P + "accounts::forgotten_password_verification_and_change_of_address",
    "F-28-07": API_P + "accounts::forgotten_password_verification_and_change_of_address",
    "F-28-08": API_P + "accounts::forgotten_password_verification_and_change_of_address",
    "F-28-09": API_P + "accounts::forgotten_password_verification_and_change_of_address",
    "F-28-10": API_P + "accounts::forgotten_password_verification_and_change_of_address",
    "F-16-01": API_P + "team::roles_follow_their_rules",
    "F-16-02": API_P + "team::roles_follow_their_rules",
    "F-16-03": API_P + "team::roles_follow_their_rules, team::nobody_gives_more_than_they_have",
    "F-16-04": API_P + "team::roles_follow_their_rules",
    "F-16-05": API_P + "team::roles_follow_their_rules",
    "F-17-01": API_P + "team::an_invitation_opens_one_account_with_its_role",
    "F-17-02": API_P + "team::an_invitation_opens_one_account_with_its_role",
    "F-17-03": API_P + "team::an_invitation_opens_one_account_with_its_role, team::an_invitation_sent_by_mail_is_not_shown_and_expires",
    "F-17-04": API_P + "team::disabled_and_removed_people_lose_their_access",
    "F-17-05": API_P + "team::disabled_and_removed_people_lose_their_access",
    "F-18-01": API_P + "team::nobody_gives_more_than_they_have",
    "F-18-02": API_P + "team::workspaces_do_not_see_each_other",
    "F-18-03": API_P + "team::nobody_gives_more_than_they_have",
    "F-18-04": API_P + "team::a_deleted_workspace_leaves_nothing",
    "F-18-05": API_P + "team::workspaces_do_not_see_each_other",
    "F-18-06": API_P + "team::nobody_gives_more_than_they_have",
    "F-18-07": API_P + "team::an_invitation_opens_one_account_with_its_role",
    "F-18-08": API_P + "team::nobody_gives_more_than_they_have",
    "F-18-09": API_P + "team::disabled_and_removed_people_lose_their_access",
    "F-18-10": API_P + "team::shared_items_are_used_but_not_changed",
    "F-22-07": API_P + "events::files_made_by_openai_are_downloaded · docs/TESTING.md (widget officiel)",
    "X-EMBED": "docs/TESTING.md (widget VibeFlow, puis widget officiel)",
    "X-CA-SSE-1": "docs/TESTING.md (flowise-embed 3.1.6 non modifié) · " + API_P + "runs::a_standard_client_reads_the_stream",
    "X-CA-SSE-2": API_P + "events::every_event_has_the_shape_of_the_original (22 événements ; les 4 autres viennent des moteurs V1 retirés, VF-ADR-53)",
    "X-CA-AUTH-9": "vibeflow-crypto::tests::hashes_of_the_original_libraries · " + API_P + "accounts::accounts_and_keys_of_an_original_database (hachages faits par bcryptjs 2.4.3 et Node, base synthétique)",
    "X-CA-API-1": API_P + "contract::every_endpoint_of_the_original_is_known, every_endpoint_asks_for_its_permission (écarts : VF-ADR-53)",
    "X-CA-API-3": API_P + "accounts::an_api_key_never_reaches_the_administration",
    "X-CA-AUTH-6": API_P + "accounts::a_member_only_does_what_the_role_allows",
    "X-CA-AUTH-7": API_P + "accounts::areas_outside_this_edition_are_closed",
    "X-CA-DB-1": "vibeflow-db::tests::takeover_of_an_original_database (base synthétique, rejouée depuis les migrations de l'original)",
    "X-CA-DB-2": "vibeflow-db::server_tests::the_schema_is_the_same_everywhere (SQLite, PostgreSQL 17.9, MySQL 8.4.4, MariaDB 11.4.5)",
    "X-CA-DB-4": "vibeflow-db::server_tests::encrypted_connections (PostgreSQL 17.9, MySQL 8.4.4, MariaDB 11.4.5)",
    "X-CA-DB-5": "vibeflow-db::tests::a_failed_migration_undoes_itself_only",
    "X-CA-Q-1": API_P + "queue::same_answers_as_a_single_process",
    "X-CA-Q-2": QUEUE + "a_worker_that_disappears · docs/TESTING.md (plusieurs processus)",
    "X-CA-Q-3": QUEUE + "finished_jobs_are_limited",
    "X-CA-Q-4": QUEUE + "cancelled_before_and_during · " + API_P + "queue::a_run_is_stopped_from_another_server",
    "X-CA-Q-5": API_P + "queue::documents_are_processed_by_a_worker",
    "X-CA-RL-3": API_P + "queue::limits_are_counted_once_for_all_the_servers",
    "X-CA-SSE-3": QUEUE + "events_arrive_in_less_than_a_tenth_of_a_second · docs/TESTING.md (plusieurs processus)",
    "X-T-SSE-05": QUEUE + "jobs_events_and_errors · " + API_P + "queue::every_token_arrives_while_the_run_goes_on",
    "X-CA-SSE-5": API_P + "runs::webhook_executions_are_observed_live",
    "X-EXPORT": API + "export_then_import",
    "X-CA-RAG-1": "vibeflow-rag::tests::segments_of_a_pdf",
    "X-CA-RAG-2": HYB + "from_the_source_to_the_hybrid_search, interrupted_jobs_and_available_models",
    "X-CA-RAG-3": HYB + "from_the_source_to_the_hybrid_search",
    "X-CA-RAG-4": HYB + "from_the_source_to_the_hybrid_search",
    "X-CA-RAG-5": HYB + "failures_are_shown ; vibeflow-kg::tests::an_engine_that_cannot_be_used_says_why",
    "X-CA-RAG-6": HYB + "from_the_source_to_the_hybrid_search",
    "X-CA-RAG-7": HYB + "from_the_source_to_the_hybrid_search",
    "X-CA-RAG-9": HYB + "from_the_source_to_the_hybrid_search",
    "X-CA-RAG-10": HYB + "failures_are_shown",
    "X-CA-RAG-11": HYB + "jobs_are_paused_resumed_and_cancelled",
    "X-CA-RAG-12": HYB + "from_the_source_to_the_hybrid_search",
}

# --- le code existe et compile, aucun test ne le couvre encore -------------------------------------
DONE = """
F-03-01 F-03-02 F-03-03 F-03-04 F-03-05 F-03-06 F-03-07 F-03-08 F-03-11
F-04-01 F-04-02 F-04-03 F-04-04 F-04-05 F-04-06 F-04-07
F-06-01 F-06-02 F-06-03 F-06-04 F-06-05 F-06-06 F-07-01 F-07-02 F-07-03 F-07-04
F-08-04 F-09-01 F-09-02 F-09-03 F-09-04 F-10-01 F-10-02 F-10-03 F-10-04
F-11-02 F-11-07 F-15-01 F-15-03 F-19-01 F-20-01 F-21-01 F-21-02 F-21-03 F-22-01 F-22-03 F-22-05 F-22-06
F-24-01 F-24-02 F-24-03 F-24-04 F-25-02 F-25-03 F-25-04 F-25-05 F-25-07 F-25-08 F-25-09 F-25-10 F-25-11
F-27-03 F-27-04 F-27-05 F-27-07
F-29-01 F-29-02 F-29-03 F-29-04 F-29-05 F-29-09 F-29-13
F-30-01 F-30-02 F-30-03 F-30-05 F-30-06 F-30-07 F-31-01 F-31-02 F-31-04 F-31-05 F-31-06
X-CA-API-4 X-CA-API-6 X-CA-AUTH-3 X-CA-AUTH-4 X-CA-AUTH-5 X-CA-RL-1 X-CA-QU-1 X-CA-SEC-4 X-CA-CFG-3
X-ERR-01 X-ERR-02 X-ERR-03 X-ERR-04 X-CA-TEL-1 X-CA-CF-4 X-CA-DB-3 X-SEC-02 X-SEC-03 X-SEC-04
X-CA-ST-3 X-T-SSE-06 X-CA-SSE-4 X-CA-NODE-5 X-CA-NODE-6 X-CA-CC-2 X-CA-CC-5 X-CA-CC-6
X-CA-TOOL-1 X-CA-TOOL-8 X-CA-IN-1 X-CA-IN-2 X-CA-IN-3 X-CA-IN-4 X-CA-IN-5 X-CA-DS-2 X-CA-STORE-3 X-CA-STORE-5 X-CA-NAV-3
X-VF-THEME X-VF-HOME X-VF-MARKET X-VF-SCOPE X-VF-NORESTRICT
""".split()

# --- une partie manque : ligne de TECHNICAL_DEBT.md ------------------------------------------------
PARTIAL = {
    "F-11-08": "endpoint livré et testé (contract::links_settings_and_description_of_a_store) ; aucun bouton dans l'écran",
    "X-CA-CLI-1": "`vibeflow start --port`",
    "X-CA-CLI-2": "arrêt propre en 5 s",
    "X-CA-CFG-1": "variables des fonctions livrées",
    "X-CA-LOG-1": "fichier journalier, autre format",
    "X-EXT-03": "nœuds du périmètre Agentflows V2 (VF-ADR-51)",
    "X-CA-NODE-1": "nœuds du périmètre Agentflows V2 (VF-ADR-51)",
    "X-CA-NODE-2": "flows AgentflowV2 ; les modèles et outils hors catalogue échouent à l'exécution",
    "X-CA-NODE-3": "règles testées sur des cas choisis, pas sur le corpus complet",
    "X-CA-SEC-1": "format et vecteur OpenSSL testés ; aucune base d'origine disponible",
    "X-CAT-NODES": "180 composants : 166 des 203 nœuds du périmètre Agentflows V2, 17 remplacés par une fonction de VibeFlow, 17 inaccessibles en V2, 3 services fermés (VF-ADR-51)",
    "X-CA-TOOL-10": "Slack, Brave Search, PostgreSQL et Sequential Thinking (mail_tests, server_tests) ; noms et arguments comparés à la documentation des serveurs de référence, pas à leur `tools/list`. GitHub passe par son serveur hébergé, comme l'original (VF-ADR-43)",
    "X-CAT-CRED": "credentials des modèles et outils livrés",
    "X-CA-NAV-1": "rubriques non livrées masquées",
    "X-CA-NAV-6": "export du workspace",
    "X-CA-DS-1": "identité visuelle propre, pas de comparaison au pixel",
    "X-CA-DS-4": "icônes génériques (VF-ADR-07)",
    "X-CA-PKG-1": "configuration et procédure écrites, jamais exécutées (TD-PKG-02)",
    "X-CA-PKG-2": "configuration et procédure écrites, jamais exécutées (TD-PKG-02)",
    "X-CA-PKG-3": "unité systemd écrite, jamais exécutée (TD-PKG-02)",
    "X-CA-PKG-4": "procédure écrite, jamais suivie (TD-PKG-02)",
    "X-CA-PKG-5": "README et docs/",
}

state = {}
for k in DONE:
    state[k] = {"etat": "Implémentée", "tests": "—"}
for k, why in PARTIAL.items():
    state[k] = {"etat": "Partiellement implémentée", "tests": "—", "validation": why}
for k, proof in VALID.items():
    state[k] = {"etat": "Validée", "tests": proof}
# Vérifications faites dans l'application ; complété après chaque campagne (docs/TESTING.md).
for k in (pathlib.Path(__file__).resolve().parent / "verified_in_app.txt").read_text(encoding="utf-8").split():
    state[k] = {"etat": "Validée", "tests": state.get(k, {}).get("tests", "—").replace("—", "") + (" · " if k in VALID else "") + WEB}
OUT.write_text(json.dumps(dict(sorted(state.items())), ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
print(len(state), "entrées")

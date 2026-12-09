// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The one viewer integration binary (`testing.md` §Where tests live):
//! every journey battery is a module here; the shared browser/router/DB
//! fixture lives in `common`.

mod cdr_record;
mod common;
mod config_redaction;
mod launch;
mod launch_tasks;
mod ml_dsa;
mod sign_in_post_quantum;

mod sandbox_posture;
mod serving;
mod ssr_app;
mod ssr_archetypes;
mod ssr_archive;
mod ssr_assets;
mod ssr_cohort;
mod ssr_contributions;
mod ssr_dashboard;
mod ssr_extract;
mod ssr_queues;
mod ssr_rekey;
mod ssr_server_operations;
mod ssr_server_status;

mod e2e_access_log;
mod e2e_access_policy;
mod e2e_adl2;
mod e2e_admin_ops;
mod e2e_archetypes;
mod e2e_archive;
mod e2e_audit;
mod e2e_browse;
mod e2e_care;
mod e2e_chart;
mod e2e_cohort;
mod e2e_composition;
mod e2e_compositions_filters;
mod e2e_contribution_authoring;
mod e2e_demographics;
mod e2e_directory;
mod e2e_docs_shots;
mod e2e_ehr_access;
mod e2e_ehr_ops;
mod e2e_ehr_status;
mod e2e_export;
mod e2e_extract;
mod e2e_grants;
mod e2e_justified;
mod e2e_keyboard;
mod e2e_login;
mod e2e_marks;
mod e2e_navigation;
mod e2e_no_script;
mod e2e_operations;
mod e2e_paging;
mod e2e_queues;
mod e2e_registers;
mod e2e_rekey;
mod e2e_repository;
mod e2e_retention;
mod e2e_scopes;
mod e2e_server_admin;
mod e2e_session_expiry;
mod e2e_signatures;
mod e2e_stored_query_runner;
mod e2e_system;
mod e2e_tags;
mod e2e_template_releases;
mod e2e_terminology;

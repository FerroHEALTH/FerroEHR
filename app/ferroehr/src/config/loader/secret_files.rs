// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `*_file` secret siblings, each resolved into its secret field after the
//! sources are merged. No openEHR spec governs configuration: our own design.

use std::path::Path;

use ferrohealth_secret::file::{SecretError, read_secret, read_secret_file};
use ferrohealth_secret::secret_url::SecretUrl;

use crate::config::FerroEhrConfig;
use crate::config::loader::ConfigError;
use crate::db::DbConfig;
use crate::db::domain::Domain;

/// Resolves every `*_file` sibling into its secret field.
///
/// The key-or-file rule is `ferrohealth-secret`'s: a file's trailing line
/// ending is removed, an empty file is refused, and both set is refused.
pub(super) fn resolve_all(config: &mut FerroEhrConfig, errors: &mut Vec<ConfigError>) {
    let signing = &mut config.record.signing;
    resolve(
        "record.signing.key_passphrase",
        &mut signing.key_passphrase,
        signing.key_passphrase_file.take().as_deref(),
        errors,
    );
    let s3 = &mut config.record.multimedia.s3;
    resolve(
        "record.multimedia.s3.secret_access_key",
        &mut s3.secret_access_key,
        s3.secret_access_key_file.take().as_deref(),
        errors,
    );
    let azblob = &mut config.record.multimedia.azblob;
    resolve(
        "record.multimedia.azblob.account_key",
        &mut azblob.account_key,
        azblob.account_key_file.take().as_deref(),
        errors,
    );
    resolve(
        "record.multimedia.azblob.sas_token",
        &mut azblob.sas_token,
        azblob.sas_token_file.take().as_deref(),
        errors,
    );
    let gcs = &mut config.record.multimedia.gcs;
    resolve(
        "record.multimedia.gcs.credential",
        &mut gcs.credential,
        gcs.credential_file.take().as_deref(),
        errors,
    );
    if let Some(basic) = config.auth.shared.basic.as_mut() {
        for user in &mut basic.users {
            let key = format!("auth.basic.users[{:?}].password_hash", user.user);
            let file = user.password_hash_file.take();
            resolve(&key, &mut user.password_hash, file.as_deref(), errors);
        }
    }

    // The credential-bearing URLs with a non-empty dev default: "the operator
    // set it" means "it differs from that default".
    let default_dsn = DbConfig::default().url;
    let database = &mut config.database;
    let file = database.url_file.take();
    resolve_defaulted(
        "database.url",
        &mut database.url,
        &default_dsn,
        file.as_deref(),
        errors,
    );
    for domain in Domain::ALL {
        let settings = database.domain_mut(domain);
        let file = settings.url_file.take();
        resolve(
            &format!("database.{domain}.url"),
            &mut settings.url,
            file.as_deref(),
            errors,
        );
        let file = settings.migrate_url_file.take();
        resolve(
            &format!("database.{domain}.migrate_url"),
            &mut settings.migrate_url,
            file.as_deref(),
            errors,
        );
        let file = settings.listen_url_file.take();
        resolve(
            &format!("database.{domain}.listen_url"),
            &mut settings.listen_url,
            file.as_deref(),
            errors,
        );
    }
    resolve(
        "database.listen_url",
        &mut database.listen_url,
        database.listen_url_file.take().as_deref(),
        errors,
    );
    resolve(
        "database.migrate_url",
        &mut database.migrate_url,
        database.migrate_url_file.take().as_deref(),
        errors,
    );
}

/// Resolves the optional secret `key` from its inline value or its file.
fn resolve<T: From<secrecy::SecretString>>(
    key: &str,
    target: &mut Option<T>,
    file: Option<&Path>,
    errors: &mut Vec<ConfigError>,
) {
    match read_secret(key, target.take(), file) {
        Ok(value) => *target = value,
        Err(error) => errors.push(error.into()),
    }
}

/// Resolves the URL `key`, whose unset state is its own default value, from
/// its file.
fn resolve_defaulted(
    key: &str,
    target: &mut SecretUrl,
    default: &SecretUrl,
    file: Option<&Path>,
    errors: &mut Vec<ConfigError>,
) {
    let Some(path) = file else { return };
    if target.expose() != default.expose() {
        errors.push(
            SecretError::Both {
                key: key.to_owned(),
            }
            .into(),
        );
        return;
    }
    match read_secret_file(key, path) {
        Ok(url) => *target = SecretUrl::from(url),
        Err(error) => errors.push(error.into()),
    }
}

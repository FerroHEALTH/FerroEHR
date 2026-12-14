// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! How the gathered intake writers write (`[audit.store] gather_window` and
//! `gather_writers`), and the writer of a store started on first use. No
//! specification governs it: our own design.

/// The longest gather window a deployment may set
/// (`[audit.store] gather_window`): each request that writes an entry waits
/// up to it, against a read target of 15 ms (#6242).
pub const GATHER_WINDOW_MAX: std::time::Duration = std::time::Duration::from_millis(1);

/// The most gathered writes a deployment may keep in flight at once
/// (`[audit.store] gather_writers`), each on a connection of the audit pool.
pub const GATHER_WRITERS_MAX: u16 = 8;

/// How the gathered writers write (`[audit.store]`): how long each waits
/// after the first waiting entry for more, and how many write at once.
#[derive(Debug, Clone, Copy)]
pub struct Gathering {
    /// How long a writer waits after the first waiting entry for more.
    pub window: std::time::Duration,
    /// How many gathered writes may be in flight at once.
    pub writers: u16,
    /// When a gathered write answers (`[audit.store] read_durability`).
    pub durability: crate::system_log::config::ReadDurability,
}

impl Default for Gathering {
    fn default() -> Self {
        (&crate::system_log::config::StoreConfig::default()).into()
    }
}

impl From<&crate::system_log::config::StoreConfig> for Gathering {
    fn from(store: &crate::system_log::config::StoreConfig) -> Self {
        Self {
            window: store.gather_window.get(),
            writers: store.gather_writers,
            durability: store.read_durability,
        }
    }
}

/// The gathered writer of a store, started on first use as its
/// [`Gathering`] sets.
#[derive(Debug, Default)]
pub struct Gathered {
    writer: std::sync::OnceLock<super::GroupWriter>,
    gathering: Gathering,
}

impl Gathered {
    /// A writer not yet started, writing as `gathering` sets.
    #[must_use]
    pub fn new(gathering: Gathering) -> Self {
        Self {
            writer: std::sync::OnceLock::new(),
            gathering,
        }
    }

    /// Stops the started writer's durability watch once every entry it
    /// answered is durable; a writer never started has none.
    pub async fn retire(&self) {
        if let Some(writer) = self.writer.get() {
            writer.retire().await;
        }
    }

    /// The writer over `pool`, started on the running runtime on first use.
    pub fn writer(&self, pool: &sqlx::PgPool) -> &super::GroupWriter {
        self.writer
            .get_or_init(|| super::GroupWriter::spawn_gathering(pool, self.gathering))
    }
}

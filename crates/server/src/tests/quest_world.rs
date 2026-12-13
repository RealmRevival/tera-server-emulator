// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use tera_database::Container;

/// The next journal update. Outside world entry it carries only the quests whose task
/// changed, as on the historical server.
async fn next_quest_snapshot(client: &mut TestClient) -> S_QUEST_INFO {
    client.receive_next().await
}

mod branches;
mod dialogue;
mod gathering;
mod rescue;
mod rewards;
mod territories;
mod travel;

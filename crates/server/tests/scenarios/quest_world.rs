// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use tera_database::Container;

/// The next journal update. Outside world entry it carries only the quests whose task
/// changed.
async fn next_quest_snapshot(client: &mut TestClient) -> S_QUEST_INFO {
    client.receive_next().await
}

mod branches;
mod dialogue;
mod dungeon_script;
mod gathering;
mod rescue;
mod rewards;
mod story;
mod territories;
mod travel;

//! iii fx: what `iii-directory` touches outside its own process.
//!
//! A function names these types on the line of each operation, as
//! `.fx::<Write<SkillsFolder>>()`. Each folder is a key of the worker
//! configuration, with the default the worker uses when the key is missing.
//! Skills and system prompts live under the skills folders, agent profiles
//! under the agents folders, and the kit state under the project folder.

use iii_sdk::fx::{Address, Function, Host, Location, Place, Resource};

macro_rules! folder {
    ($(#[$doc:meta])* $name:ident, $key:literal, $default:literal) => {
        $(#[$doc])*
        pub struct $name;

        impl Resource for $name {
            const PLACE: Place = Place::Folder {
                path: Location::Config { key: $key, default: Some($default) },
            };
        }
    };
}

folder!(
    /// `skills_folder`: skills and system prompts, the target of downloads.
    SkillsFolder, "skills_folder", "skills"
);
folder!(
    /// `local_skills_folder`: skills and system prompts that shadow the global ones.
    LocalSkillsFolder, "local_skills_folder", "skills/iii"
);
folder!(
    /// `agents_folder`: the read-write agent profiles.
    AgentsFolder, "agents_folder", "agents"
);
folder!(
    /// `global_agents_folder`: the user-global agent profiles, edited in place.
    GlobalAgentsFolder, "global_agents_folder", "~/.iii/agents"
);
folder!(
    /// `agents_skills_folder`: skills of other agent tools. The worker only reads it.
    AgentsSkillsFolder, "agents_skills_folder", ".agents/skills"
);
folder!(
    /// `global_agents_skills_folder`: the user-global side of the above. Read only.
    GlobalAgentsSkillsFolder, "global_agents_skills_folder", "~/.agents/skills"
);
folder!(
    /// `claude_skills_folder`: where a kit puts its Claude Code skills.
    ClaudeSkillsFolder, "claude_skills_folder", "~/.claude/skills"
);
folder!(
    /// `function_search_model_path`: the local search model bundle.
    SearchModel, "function_search_model_path", "~/.cache/iii/all-MiniLM-L6-v2-c9745ed1d9f207416be6d2e6f8de32d1f16199bf"
);

/// The project folder: `kits.lock`, the pending kit plans, the update check
/// cache and the backups sit in it (`III_COMPOSE_DIR`, else the working folder).
pub struct ProjectFolder;

impl Resource for ProjectFolder {
    const PLACE: Place = Place::Folder {
        path: Location::Env {
            key: "III_COMPOSE_DIR",
            default: Some("."),
        },
    };
}

/// The workers registry (`registry_url`).
pub struct Registry;

impl Host for Registry {
    const ADDRESS: Address = Address::Config {
        key: "registry_url",
        default: Some("https://api.workers.iii.dev"),
    };
}

/// The host of the search model files.
pub struct ModelHub;

impl Host for ModelHub {
    const ADDRESS: Address = Address::Fixed {
        host: "huggingface.co",
        port: 443,
    };
}

/// The functions that the worker calls with an id that is a value in code.
pub struct ComposeStatus;

impl Function for ComposeStatus {
    const ID: &'static str = "compose::status";
}

//! iii fx: what `iii-directory` touches outside its own process.
//!
//! A function names these types on the line of each operation, as
//! `.fx::<Write<SkillsFolder>>()`. Each folder is a key of the worker
//! configuration, with the default the worker uses when the key is missing.
//! Skills and system prompts live under the skills folders, agent profiles
//! under the agents folders, and the kit state under the project folder.

//!
//! Not typed, for lack of an SDK kind: the `git clone` child process of
//! `directory::skills::download_from_repo`, and of `directory::skills::download`
//! with a `repo` (it runs a process, reaches any host and writes a temporary
//! folder), and the `$TMPDIR` staging of that download.

use iii_sdk::fx::{Address, Host, Location, Place, Resource};

/// `skills_folder`: skills and system prompts, the target of downloads.
pub struct SkillsFolder;

impl Resource for SkillsFolder {
    const PLACE: Place = Place::Folder {
        path: Location::Config {
            key: "skills_folder",
            default: Some("skills"),
        },
    };
}

/// `local_skills_folder`: skills and system prompts that shadow the global ones.
pub struct LocalSkillsFolder;

impl Resource for LocalSkillsFolder {
    const PLACE: Place = Place::Folder {
        path: Location::Config {
            key: "local_skills_folder",
            default: Some("skills/iii"),
        },
    };
}

/// `agents_folder`: the read-write agent profiles.
pub struct AgentsFolder;

impl Resource for AgentsFolder {
    const PLACE: Place = Place::Folder {
        path: Location::Config {
            key: "agents_folder",
            default: Some("agents"),
        },
    };
}

/// `global_agents_folder`: the user-global agent profiles, edited in place.
pub struct GlobalAgentsFolder;

impl Resource for GlobalAgentsFolder {
    const PLACE: Place = Place::Folder {
        path: Location::Config {
            key: "global_agents_folder",
            default: Some("~/.iii/agents"),
        },
    };
}

/// `agents_skills_folder`: skills of other agent tools. The worker only reads it.
pub struct AgentsSkillsFolder;

impl Resource for AgentsSkillsFolder {
    const PLACE: Place = Place::Folder {
        path: Location::Config {
            key: "agents_skills_folder",
            default: Some(".agents/skills"),
        },
    };
}

/// `global_agents_skills_folder`: the user-global side of the above. Read only.
pub struct GlobalAgentsSkillsFolder;

impl Resource for GlobalAgentsSkillsFolder {
    const PLACE: Place = Place::Folder {
        path: Location::Config {
            key: "global_agents_skills_folder",
            default: Some("~/.agents/skills"),
        },
    };
}

/// `claude_skills_folder`: where a kit puts its Claude Code skills.
pub struct ClaudeSkillsFolder;

impl Resource for ClaudeSkillsFolder {
    const PLACE: Place = Place::Folder {
        path: Location::Config {
            key: "claude_skills_folder",
            default: Some("~/.claude/skills"),
        },
    };
}

/// `kit_agents_skills_folder`: where a kit puts its skills for the other
/// coding agents.
pub struct KitAgentsSkillsFolder;

impl Resource for KitAgentsSkillsFolder {
    const PLACE: Place = Place::Folder {
        path: Location::Config {
            key: "kit_agents_skills_folder",
            default: Some("~/.agents/skills"),
        },
    };
}

/// `function_search_model_path`: the local search model bundle.
pub struct SearchModel;

impl Resource for SearchModel {
    const PLACE: Place = Place::Folder {
        path: Location::Config {
            key: "function_search_model_path",
            default: Some("~/.cache/iii/all-MiniLM-L6-v2-c9745ed1d9f207416be6d2e6f8de32d1f16199bf"),
        },
    };
}

/// The project folder: `kits.lock`, the pending kit plans, the update check
/// cache and the backups sit in it (`III_COMPOSE_DIR`, else the working folder).
/// Limit: when `III_COMPOSE_FILE` is set, the project folder is the parent of that
/// file (`kits/paths.rs`), which this place does not follow. Compose sets both
/// to the same folder.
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

/// The sessions that the `pre-generate` hook already hinted, in memory.
pub struct HintSessions;

impl Resource for HintSessions {
    const PLACE: Place = Place::Memory {
        name: "hinted sessions",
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

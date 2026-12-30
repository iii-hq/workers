
-- Which work made a commit (6.1.5), for as long as the work is kept. A commit two pieces of
-- work may have made is not here: no author is better than a wrong one.
CREATE TABLE commit_made (
    sha TEXT PRIMARY KEY,
    activity_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    -- When it was made, in Unix milliseconds.
    at INTEGER NOT NULL
);
CREATE INDEX commit_made_activity ON commit_made (activity_id);
CREATE INDEX commit_made_at ON commit_made (at);

-- What an agent of this machine fixes in iii cloud (6.2.5). `about` is the deployment or the
-- incident, or `errors` or `unpublished` when it is neither.
CREATE TABLE fixes (
    activity_id TEXT NOT NULL,
    environment_id TEXT NOT NULL,
    about TEXT NOT NULL,
    deployment_id TEXT,
    incident_id TEXT,
    at INTEGER NOT NULL,
    -- What the iii-cloud worker last said of it: {state, why, files, checked_at, pull_url}.
    last TEXT,
    -- When the fix went live, or was put aside.
    closed_at INTEGER,
    PRIMARY KEY (activity_id, environment_id, about)
);
CREATE INDEX fixes_environment ON fixes (environment_id, at)

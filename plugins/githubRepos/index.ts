const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native, RestAPI } = equicord;

interface GitHubRepo {
    id: number;
    name: string;
    html_url: string;
    description: string | null;
    stargazers_count: number;
    language: string | null;
    fork: boolean;
}

interface GitHubOrg {
    login: string;
    avatar_url: string;
}

interface GitHubConnection {
    id?: string;
    name: string;
}

let active = false;
let removeSection: (() => void) | null = null;

function syncSectionMeta() {
    if (!active) return;
    ui.profileSections.update("github-repos", {
        showStars: settings.store.showStars,
        showLanguage: settings.store.showLanguage,
    });
}

const settings = definePluginSettings({
    showStars: {
        type: OptionType.BOOLEAN,
        description: "Show repository stars",
        default: true,
        onChange: syncSectionMeta,
    },
    showLanguage: {
        type: OptionType.BOOLEAN,
        description: "Show repository language",
        default: true,
        onChange: syncSectionMeta,
    },
});

function sortReposByStars(repos: GitHubRepo[]): GitHubRepo[] {
    return [...repos].sort((a, b) => (b.stargazers_count ?? 0) - (a.stargazers_count ?? 0));
}

function formatRepoLines(repos: GitHubRepo[]): string[] {
    return repos.map(r => {
        const stars = settings.store.showStars ? ` ★${r.stargazers_count ?? 0}` : "";
        const lang = settings.store.showLanguage && r.language ? ` [${r.language}]` : "";
        const fork = r.fork ? " (fork)" : "";
        const desc = r.description ? ` — ${r.description}` : "";
        return `• ${r.name}${fork}${lang}${stars}${desc}`;
    });
}

async function resolveGithubConnection(userId: string, guildId?: string): Promise<GitHubConnection | undefined> {
    if (!userId) return;
    const response = await RestAPI.get<{ connected_accounts?: { type: string; id?: string; name: string; }[]; }>({
        url: `/users/${userId}/profile`,
        query: guildId ? { guild_id: guildId } : undefined,
    });
    const acc = response.body?.connected_accounts?.find(account => account.type === "github");
    if (!acc?.name) return;
    return { id: acc.id, name: acc.name };
}

async function fetchUserInfo(username: string): Promise<{ login: string; public_repos: number; } | null> {
    try {
        const res = await fetch(`https://api.github.com/users/${encodeURIComponent(username)}`);
        if (!res.ok) return null;
        return await res.json();
    } catch {
        return null;
    }
}

async function fetchReposByUserId(githubId: string, perPage = 30): Promise<GitHubRepo[] | null> {
    if (!githubId) return null;
    try {
        const res = await fetch(`https://api.github.com/user/${encodeURIComponent(githubId)}/repos?sort=stars&direction=desc&per_page=${perPage}`);
        if (!res.ok) return null;
        const data = await res.json<GitHubRepo[]>();
        return Array.isArray(data) ? sortReposByStars(data) : null;
    } catch {
        return null;
    }
}

async function fetchReposByUsername(username: string, perPage = 30): Promise<GitHubRepo[]> {
    const res = await fetch(`https://api.github.com/users/${encodeURIComponent(username)}/repos?sort=stars&direction=desc&per_page=${perPage}`);
    if (!res.ok) throw new Error(`GitHub returned ${res.status}`);
    const data = await res.json<GitHubRepo[]>();
    return Array.isArray(data) ? sortReposByStars(data) : [];
}

async function fetchUserOrgs(username: string): Promise<GitHubOrg[]> {
    try {
        const res = await fetch(`https://api.github.com/users/${encodeURIComponent(username)}/orgs`);
        if (!res.ok) return [];
        const data = await res.json<GitHubOrg[]>();
        return Array.isArray(data) ? data : [];
    } catch {
        return [];
    }
}

async function fetchOrgRepos(org: string, perPage = 30): Promise<GitHubRepo[]> {
    try {
        const res = await fetch(`https://api.github.com/orgs/${encodeURIComponent(org)}/repos?sort=stars&direction=desc&per_page=${perPage}`);
        if (!res.ok) return [];
        const data = await res.json<GitHubRepo[]>();
        return Array.isArray(data) ? sortReposByStars(data) : [];
    } catch {
        return [];
    }
}

async function loadProfileRepos(conn: GitHubConnection) {
    const userInfo = await fetchUserInfo(conn.name);
    const canonicalName = userInfo?.login || conn.name;
    // Match upstream: try numeric GitHub user ID first, then fall back to username
    let personalRepos = conn.id ? await fetchReposByUserId(conn.id) : null;
    if (!personalRepos) personalRepos = await fetchReposByUsername(canonicalName);

    const orgs = await fetchUserOrgs(canonicalName);
    const orgEntries = await Promise.all(
        orgs.slice(0, 5).map(async org => ({ org: org.login, repos: await fetchOrgRepos(org.login, 5) }))
    );
    const nonEmptyOrgs = orgEntries.filter(entry => entry.repos.length > 0);
    return { username: canonicalName, totalRepos: userInfo?.public_repos ?? personalRepos.length, personalRepos, orgs: nonEmptyOrgs };
}

definePlugin({
    name: "GitHubRepos",
    description: "Displays a user's public GitHub repositories in their profile",
    tags: ["Appearance"],
    authors: [
        { name: "talhakf", id: "1140716160560676976" },
        { name: "Panniku", id: "703634705152606318" },
        { name: "Benjii", id: "463702169443368970" },
    ],
    settings,

    start() {
        active = true;
        removeSection = ui.profileSections.add("github-repos", {
            icon: "icons/AngleBrackets.svg",
            label: "GitHub Repositories",
            tooltip: "View public GitHub repositories",
            showStars: settings.store.showStars,
            showLanguage: settings.store.showLanguage,
            async onClick(event) {
                const userId = event.userId || stores.me()?.id || "";
                try {
                    const conn = await resolveGithubConnection(userId, event.guildId);
                    if (!active) return;
                    if (!conn) {
                        native.showToast?.("This profile has no public GitHub connection.", "info");
                        return;
                    }
                    const { username, totalRepos, personalRepos, orgs } = await loadProfileRepos(conn);
                    if (!active) return;
                    syncSectionMeta();
                    const sections: string[] = [];
                    if (personalRepos.length) {
                        sections.push(...formatRepoLines(personalRepos.slice(0, 10)));
                    }
                    for (const { org, repos } of orgs) {
                        sections.push(`\n${org} (${repos.length} repos):`, ...formatRepoLines(repos.slice(0, 3)));
                    }
                    ui.modals.confirm({
                        title: `${username}'s GitHub Repositories (${totalRepos})`,
                        body: sections.join("\n") || "No public repositories.",
                        confirmText: "View on GitHub",
                        onConfirm() {
                            native.openExternal?.(`https://github.com/${encodeURIComponent(username)}?tab=repositories`);
                        },
                    });
                } catch {
                    if (active) native.showToast?.("Could not load the public GitHub repositories.", "danger");
                }
            },
        });
    },

    stop() {
        active = false;
        removeSection?.();
        removeSection = null;
    },

    commands: [
        {
            name: "ghrepos",
            description: "List top public GitHub repositories for a GitHub username",
            usage: "/ghrepos <username>",
            execute(ctx) {
                const user = ctx.rawArgs.trim();
                if (!user) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /ghrepos <githubUsername>");
                    return { cancel: true };
                }
                void fetchReposByUsername(user)
                    .then(repos => {
                        if (!active) return;
                        if (!repos.length) {
                            messages.sendBotMessage(ctx.channelId, `No public GitHub repos found for ${user}.`);
                            return;
                        }
                        const lines = formatRepoLines(repos.slice(0, 5));
                        messages.sendBotMessage(ctx.channelId, `GitHub repos for ${user}:\n${lines.join("\n")}`);
                    })
                    .catch(() => {
                        if (active) messages.sendBotMessage(ctx.channelId, `GitHubRepos: failed to fetch repos for ${user}.`);
                    });
                return { cancel: true };
            },
        },
    ],
});

const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native } = equicord;

const settings = definePluginSettings({
    showStars: {
        type: OptionType.BOOLEAN,
        description: "Show repository stars",
        default: true,
    },
    showLanguage: {
        type: OptionType.BOOLEAN,
        description: "Show repository language",
        default: true,
    },
});

let removeSection: (() => void) | null = null;

function formatRepoLines(repos: any[]): string[] {
    return repos.map(r => {
        const stars = settings.store.showStars ? ` ★${r.stargazers_count ?? 0}` : "";
        const lang = settings.store.showLanguage && r.language ? ` [${r.language}]` : "";
        return `• ${r.name}${lang}${stars}`;
    });
}

function resolveGithubUsername(userId: string): string | null {
    const user = userId ? stores.user(userId) : undefined;
    if (!user) return null;
    if (Array.isArray(user.connected_accounts)) {
        const gh = user.connected_accounts.find((a: any) => a?.type === "github" && typeof a?.name === "string");
        if (gh?.name) return gh.name.trim();
    }
    if (typeof user.bio === "string") {
        const match = user.bio.match(/github\.com\/([a-zA-Z0-9-]{1,39})/i);
        if (match?.[1]) return match[1];
    }
    return typeof user.username === "string" && user.username ? user.username : null;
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
        removeSection = ui.profileSections.add("github-repos", {
            label: "GitHub Repositories",
            showStars: settings.store.showStars,
            showLanguage: settings.store.showLanguage,
            onClick(event) {
                const userId = event.userId || stores.me()?.id || "";
                const ghUser = resolveGithubUsername(userId);
                if (!ghUser) {
                    native.showToast?.("GitHubRepos: no GitHub username resolved (use /ghrepos <username>)", "warning");
                    return;
                }
                native.showToast?.(`GitHubRepos: fetching repos for ${ghUser}…`, "info");
                void fetch(`https://api.github.com/users/${encodeURIComponent(ghUser)}/repos?sort=stars&per_page=5`)
                    .then(r => r.json<any[]>())
                    .then(repos => {
                        if (!Array.isArray(repos) || !repos.length) {
                            native.showToast?.(`GitHubRepos: no public repos found for ${ghUser}`, "info");
                            return;
                        }
                        const profileUrl = `https://github.com/${encodeURIComponent(ghUser)}`;
                        native.copyToClipboard?.(profileUrl);
                        ui.modals.confirm({
                            title: `GitHub Repos — ${ghUser}`,
                            body: `${formatRepoLines(repos).join("\n")}\n\nProfile URL copied: ${profileUrl}`,
                            confirmText: "Open on GitHub",
                            onConfirm() {
                                native.openExternal?.(profileUrl);
                            },
                        });
                    })
                    .catch(() => {
                        native.showToast?.(`GitHubRepos: failed to fetch repos for ${ghUser}`, "danger");
                    });
            },
        });
    },

    stop() {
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
                void fetch(`https://api.github.com/users/${encodeURIComponent(user)}/repos?sort=stars&per_page=5`)
                    .then(r => r.json<any[]>())
                    .then(repos => {
                        if (!Array.isArray(repos) || !repos.length) {
                            messages.sendBotMessage(ctx.channelId, `No public GitHub repos found for ${user}.`);
                            return;
                        }
                        const lines = formatRepoLines(repos);
                        messages.sendBotMessage(ctx.channelId, `GitHub repos for ${user}:\n${lines.join("\n")}`);
                    })
                    .catch(() => messages.sendBotMessage(ctx.channelId, `GitHubRepos: failed to fetch repos for ${user}.`));
                return { cancel: true };
            },
        },
    ],
});

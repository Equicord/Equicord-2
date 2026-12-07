const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native, RestAPI } = equicord;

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

async function resolveGithubUsername(userId: string, guildId?: string): Promise<string | undefined> {
    if (!userId) return;
    const response = await RestAPI.get<{ connected_accounts?: { type: string; name: string }[] }>({
        url: `/users/${userId}/profile`,
        query: guildId ? { guild_id: guildId } : undefined,
    });
    return response.body?.connected_accounts?.find(account => account.type === "github")?.name;
}

async function fetchRepos(username: string): Promise<any[]> {
    const response = await fetch(`https://api.github.com/users/${encodeURIComponent(username)}/repos?per_page=100`);
    if (!response.ok) throw new Error(`GitHub returned ${response.status}`);
    const repos = await response.json<any[]>();
    return Array.isArray(repos)
        ? repos.sort((a, b) => (b.stargazers_count ?? 0) - (a.stargazers_count ?? 0))
        : [];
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
            icon: "icons/AngleBrackets.svg",
            label: "GitHub Repositories",
            showStars: settings.store.showStars,
            showLanguage: settings.store.showLanguage,
            async onClick(event) {
                const userId = event.userId || stores.me()?.id || "";
                try {
                    const username = await resolveGithubUsername(userId, event.guildId);
                    if (!username) {
                        native.showToast?.("This profile has no public GitHub connection.", "info");
                        return;
                    }
                    const repos = await fetchRepos(username);
                    ui.profileSections.update("github-repos", {
                        showStars: settings.store.showStars,
                        showLanguage: settings.store.showLanguage,
                    });
                    ui.modals.confirm({
                        title: `GitHub Repositories · ${username}`,
                        body: formatRepoLines(repos.slice(0, 12)).join("\n") || "No public repositories.",
                        confirmText: "Open on GitHub",
                        onConfirm() {
                            native.openExternal?.(`https://github.com/${encodeURIComponent(username)}?tab=repositories`);
                        },
                    });
                } catch {
                    native.showToast?.("Could not load the public GitHub repositories.", "danger");
                }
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
                void fetchRepos(user)
                    .then(repos => {
                        if (!Array.isArray(repos) || !repos.length) {
                            messages.sendBotMessage(ctx.channelId, `No public GitHub repos found for ${user}.`);
                            return;
                        }
                        const lines = formatRepoLines(repos.slice(0, 5));
                        messages.sendBotMessage(ctx.channelId, `GitHub repos for ${user}:\n${lines.join("\n")}`);
                    })
                    .catch(() => messages.sendBotMessage(ctx.channelId, `GitHubRepos: failed to fetch repos for ${user}.`));
                return { cancel: true };
            },
        },
    ],
});

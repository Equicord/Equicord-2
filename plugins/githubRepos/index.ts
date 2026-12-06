const { OptionType, definePlugin, definePluginSettings, ui, messages } = equicord;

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
                        const lines = repos.map(r => {
                            const stars = settings.store.showStars ? ` ★${r.stargazers_count ?? 0}` : "";
                            const lang = settings.store.showLanguage && r.language ? ` [${r.language}]` : "";
                            return `• ${r.name}${lang}${stars}`;
                        });
                        messages.sendBotMessage(ctx.channelId, `GitHub repos for ${user}:\n${lines.join("\n")}`);
                    })
                    .catch(() => messages.sendBotMessage(ctx.channelId, `GitHubRepos: failed to fetch repos for ${user}.`));
                return { cancel: true };
            },
        },
    ],
});

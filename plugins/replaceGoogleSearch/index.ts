const { OptionType, definePlugin, definePluginSettings, native } = equicord;

const DefaultEngines: Record<string, string> = {
    Google: "https://www.google.com/search?q=",
    DuckDuckGo: "https://duckduckgo.com/?q=",
    Brave: "https://search.brave.com/search?q=",
    Bing: "https://www.bing.com/search?q=",
    Yahoo: "https://search.yahoo.com/search?p=",
    Yandex: "https://yandex.com/search/?text=",
    GitHub: "https://github.com/search?q=",
    Reddit: "https://www.reddit.com/search?q=",
    Wikipedia: "https://wikipedia.org/w/index.php?search=",
    Startpage: "https://www.startpage.com/sp/search?query=",
    Kagi: "https://kagi.com/search?q=",
};

const settings = definePluginSettings({
    customEngineName: {
        description: "Name of the custom search engine",
        type: OptionType.STRING,
        default: "",
        placeholder: "Google",
    },
    customEngineURL: {
        description: "The URL of your Engine",
        type: OptionType.STRING,
        default: "",
        placeholder: "https://google.com/search?q=",
    },
    replacementEngine: {
        description: "Replace with a specific search engine instead of adding a menu",
        type: OptionType.SELECT,
        options: [
            { label: "Off", value: "off", default: true },
            { label: "Custom Engine", value: "custom" },
            ...Object.keys(DefaultEngines).map(engine => ({ label: engine, value: engine })),
        ],
    },
});

definePlugin({
    name: "ReplaceGoogleSearch",
    description: "Replaces the Google search with different Engine(s)",
    authors: [
        { name: "Moxxie", id: "712653921692155965" },
        { name: "Ethan", id: "721717126523781240" },
    ],
    tags: ["Utility", "Customisation"],
    settings,

    onBeforeMessageSend(_channelId, message) {
        const m = message.content?.trim().match(/^\/search\s+(.+)$/i);
        if (!m) return;
        const query = m[1].trim();
        const choice = settings.store.replacementEngine;
        let base = DefaultEngines.Google;
        if (choice === "custom" && settings.store.customEngineURL.trim()) {
            base = settings.store.customEngineURL.trim();
        } else if (choice !== "off" && DefaultEngines[choice]) {
            base = DefaultEngines[choice];
        }
        native.openExternal?.(`${base}${encodeURIComponent(query)}`);
        return { cancel: true };
    },
});

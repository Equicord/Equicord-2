const { OptionType, RestAPI, definePlugin, definePluginSettings, native, storage, ui } = equicord;
const providerOptions = [
    { label: "Tenor", value: "tenor" },
    { label: "Giphy", value: "giphy" },
    { label: "Klipy", value: "klipy" },
] as const;
type Provider = typeof providerOptions[number]["value"];
type Gif = { title: string; url: string; };

function providers(): Provider[] {
    const fallback = settings.store.tenorKey.trim() ? "tenor" : "klipy";
    const saved = storage.get<Provider | Provider[]>("provider", fallback);
    const configured = Array.isArray(saved) ? saved : [saved];
    const available = providerOptions.map(option => option.value).filter(provider => configured.includes(provider));
    return available.length ? available : [fallback];
}

let active = false;
let searchId = 0;
let results: Gif[] = [];
let selected = "0";
let query = "";

function gif(provider: Provider, title: unknown, url: unknown): Gif[] {
    if (typeof url !== "string" || !/^https:\/\/[^\s<>]+$/.test(url)) return [];
    const name = typeof title === "string" && title.trim() ? title.trim() : "GIF";
    const source = providerOptions.find(option => option.value === provider)?.label ?? provider;
    return [{ title: `${name} · ${source}`, url }];
}

async function searchProvider(provider: Provider, query: string): Promise<Gif[]> {
    const limit = 12;
    if (provider === "klipy") {
        const { body } = await RestAPI.get<{ title?: string; url?: string; }[]>({
            url: query ? "/gifs/search" : "/gifs/trending-gifs",
            query: { ...(query ? { q: query } : {}), limit, locale: "en-US", media_format: "gif" },
        });
        return body.flatMap(item => gif(provider, item.title, item.url));
    }
    const key = (provider === "tenor" ? settings.store.tenorKey : settings.store.giphyKey).trim();
    if (!key) throw new Error("API key required");
    const params = new URLSearchParams({ ...(query ? { q: query } : {}), limit: String(limit) });
    if (provider === "tenor") {
        params.set("key", key);
        params.set("client_key", "equicord");
        const res = await fetch(`https://tenor.googleapis.com/v2/${query ? "search" : "featured"}?${params}`);
        if (!res.ok) throw new Error("Tenor request failed");
        const { results } = await res.json<{ results?: { content_description?: string; itemurl?: string; }[]; }>();
        return (results ?? []).flatMap(item => gif(provider, item.content_description, item.itemurl));
    }
    params.set("api_key", key);
    const res = await fetch(`https://api.giphy.com/v1/gifs/${query ? "search" : "trending"}?${params}`);
    if (!res.ok) throw new Error("Giphy request failed");
    const { data } = await res.json<{ data?: { title?: string; url?: string; }[]; }>();
    return (data ?? []).flatMap(item => gif(provider, item.title, item.url));
}

async function search(term: string) {
    const request = ++searchId;
    const chosen = providers();
    results = [];
    selected = "0";
    const settled = await Promise.allSettled(chosen.map(provider => searchProvider(provider, term)));
    if (!active || searchId !== request) return;
    const pages = settled.flatMap(page => page.status === "fulfilled" ? [page.value] : []);
    const seen = new Set<string>();
    for (let row = 0; row < Math.max(0, ...pages.map(page => page.length)); row++) {
        for (const page of pages) {
            const item = page[row];
            if (item && !seen.has(item.url)) {
                seen.add(item.url);
                results.push(item);
            }
        }
    }
    const failed = chosen.filter((_, index) => settled[index].status === "rejected");
    if (!results.length) {
        native.showToast?.(failed.length ? "GIF search unavailable. Check your provider settings and API keys." : "No matching GIFs.", "info");
        return;
    }
    ui.modals.confirm({
        title: "GIF search",
        body: `${results.length} results. Open the first result, or select another under GifProviderSwitcher’s settings.`,
        confirmText: "Open first GIF",
        onConfirm() { if (active && searchId === request) native.openExternal?.(results[0].url); },
    });
}

const settings = definePluginSettings({
    provider: {
        type: OptionType.COMPONENT,
        description: "Select the providers to search.",
        render(): Equicord.UiNode {
            const selected = providers();
            return {
                type: "stack",
                children: providerOptions.map(option => ({
                    type: "switch",
                    id: option.value,
                    label: option.label,
                    value: selected.includes(option.value),
                    action: option.value,
                    disabled: selected.length === 1 && selected[0] === option.value,
                })),
            };
        },
        onAction(action: string, value?: string) {
            const option = providerOptions.find(p => p.value === action);
            if (!option) return;
            const selected = new Set(providers());
            if (value === "true") selected.add(option.value);
            else selected.delete(option.value);
            if (selected.size) storage.set("provider", [...selected]);
        },
    },
    tenorKey: { type: OptionType.STRING, description: "Existing Tenor API key for GIF search.", default: "" },
    giphyKey: { type: OptionType.STRING, description: "Giphy API key for GIF search.", default: "" },
    search: {
        type: OptionType.COMPONENT,
        render(): Equicord.UiNode {
            const current = results[Number(selected)];
            return {
                type: "stack",
                children: [
                    { type: "input", id: "gif-query", value: query, placeholder: "Search GIFs", action: "query" },
                    { type: "button", id: "gif-search", label: "Search", action: "search", disabled: !active },
                    ...(results.length ? [
                        { type: "select", id: "gif-result", value: selected, options: results.map((item, index) => ({ label: item.title, value: String(index) })), action: "select" },
                        { type: "row", children: [
                            { type: "button", id: "gif-open", label: "Open GIF", action: "open" },
                            { type: "button", id: "gif-copy", label: "Copy link", action: "copy" },
                        ] },
                    ] as Equicord.UiNode[] : []),
                    ...(current ? [{ type: "text", text: current.url, color: "muted" } as const] : []),
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (!active) return;
            if (action === "query") query = value ?? "";
            if (action === "search") void search(query.trim());
            if (action === "select" && value && results[Number(value)]) selected = value;
            const item = results[Number(selected)];
            if (action === "open" && item) native.openExternal?.(item.url);
            if (action === "copy" && item) native.copyToClipboard?.(item.url);
        },
    },
});

definePlugin({
    name: "GifProviderSwitcher",
    description: "Search Tenor, Giphy, and Klipy for GIFs.",
    tags: ["Media", "Chat", "Emotes"],
    authors: [
        { name: "Lunascape", id: "383365021415243776" },
        { name: "V", id: "343383572805058560" },
    ],
    settings,
    start() { active = true; },
    stop() {
        active = false;
        searchId++;
        results = [];
        query = "";
    },
    commands: [{
        name: "gifsearch",
        usage: "/gifsearch [search term]",
        description: "Search selected GIF providers, or browse trending GIFs",
        execute(ctx) {
            query = ctx.rawArgs.trim();
            void search(query);
            return { cancel: true };
        },
    }],
});

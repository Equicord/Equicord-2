const { OptionType, RestAPI, definePlugin, definePluginSettings, native, storage, userSettings, ui } = equicord;

const providerOptions = [
    { label: "Tenor", value: "tenor" },
    { label: "Giphy", value: "giphy" },
    { label: "Klipy", value: "klipy" },
] as const;

type Provider = typeof providerOptions[number]["value"];

interface GifItem {
    id: string;
    provider: Provider;
    title: string;
    url: string;
    gifSrc?: string;
}

// Public client keys matching upstream Equicord's tenor.ts & giphy.ts
const TENOR_KEY = "3Z0688EVWYKH";
const GIPHY_KEY = "Gc7131jiJuvI7IdN0HZ1D7nh0ow5BU6g";

function getLocale(): string {
    return String(userSettings.get("locale", "en-US") || "en-US");
}

function getGiphyLang(): string {
    const locale = getLocale().toLowerCase();
    if (locale.startsWith("zh")) {
        return locale.includes("tw") || locale.includes("hant") ? "zh-TW" : "zh-CN";
    }
    return locale.split("-")[0] || "en";
}

function selectedProviders(): Provider[] {
    const saved = storage.get<Provider | Provider[]>("provider", ["tenor"]);
    const configured = Array.isArray(saved) ? saved : [saved];
    const available = providerOptions.map(o => o.value).filter(p => configured.includes(p));
    return available.length ? available : ["tenor"];
}

let active = false;
let searchId = 0;
let results: GifItem[] = [];
let selected = "0";
let query = "";

function normalizeGif(provider: Provider, id: unknown, title: unknown, url: unknown, gifSrc?: unknown): GifItem[] {
    if (typeof url !== "string" || !/^https:\/\/[^\s<>]+$/.test(url)) return [];
    const name = typeof title === "string" && title.trim() ? title.trim() : "GIF";
    const source = providerOptions.find(o => o.value === provider)?.label ?? provider;
    const safeId = typeof id === "string" || typeof id === "number" ? String(id) : url;
    const safeGifSrc = typeof gifSrc === "string" && /^https:\/\/[^\s<>]+$/.test(gifSrc) ? gifSrc : undefined;
    return [{ id: `${provider}:${safeId}`, provider, title: `${name} · ${source}`, url, gifSrc: safeGifSrc }];
}

async function searchProvider(provider: Provider, term: string, limit = 20): Promise<GifItem[]> {
    if (provider === "klipy") {
        const { body } = await RestAPI.get<{ id?: string; title?: string; url?: string; gif_src?: string; }[]>({
            url: term ? "/gifs/search" : "/gifs/trending-gifs",
            query: {
                ...(term ? { q: term } : {}),
                limit,
                locale: getLocale(),
                media_format: "gif",
            },
        });
        return (Array.isArray(body) ? body : []).flatMap(item =>
            normalizeGif(provider, item.id, item.title, item.url, item.gif_src)
        );
    }

    if (provider === "tenor") {
        const params = new URLSearchParams({
            key: TENOR_KEY,
            locale: getLocale().replace("-", "_").toLowerCase(),
            limit: String(Math.min(limit, 50)),
            ...(term ? { q: term } : {}),
        });
        const res = await fetch(`https://api.tenor.com/v1/${term ? "search" : "trending"}?${params}`);
        if (!res.ok) throw new Error(`Tenor request failed (${res.status})`);
        const data = await res.json<{
            results?: {
                id?: string;
                title?: string;
                h1_title?: string;
                itemurl?: string;
                media?: Array<Record<string, { url?: string; }>>;
            }[];
        }>();
        return (data.results ?? []).flatMap(item =>
            normalizeGif(
                provider,
                item.id,
                item.title || item.h1_title,
                item.itemurl,
                item.media?.[0]?.gif?.url,
            )
        );
    }

    const params = new URLSearchParams({
        api_key: GIPHY_KEY,
        lang: getGiphyLang(),
        limit: String(Math.min(limit, 50)),
        ...(term ? { q: term } : {}),
    });
    const res = await fetch(`https://api.giphy.com/v1/gifs/${term ? "search" : "trending"}?${params}`);
    if (!res.ok) throw new Error(`Giphy request failed (${res.status})`);
    const data = await res.json<{
        data?: {
            id?: string;
            title?: string;
            url?: string;
            images?: { original?: { url?: string; }; };
        }[];
    }>();
    return (data.data ?? []).flatMap(item =>
        normalizeGif(provider, item.id, item.title, item.url, item.images?.original?.url)
    );
}

function registerShare(item: GifItem, term: string) {
    const sep = item.id.indexOf(":");
    const provider = sep >= 0 ? item.id.slice(0, sep) : item.provider;
    const originalId = sep >= 0 ? item.id.slice(sep + 1) : item.id;
    if (provider === "tenor") {
        const params = new URLSearchParams({
            key: TENOR_KEY,
            locale: getLocale().replace("-", "_").toLowerCase(),
            id: originalId,
            q: term,
        });
        void fetch(`https://api.tenor.com/v1/registershare?${params}`).catch(() => {});
    } else if (provider === "klipy") {
        void RestAPI.post({ url: "/gifs/select", body: { id: originalId, q: term } }).catch(() => {});
    }
}

async function runSearch(term: string, forcedProviders?: Provider[]) {
    const request = ++searchId;
    const chosen = forcedProviders?.length ? forcedProviders : selectedProviders();
    results = [];
    selected = "0";

    const settled = await Promise.allSettled(chosen.map(provider => searchProvider(provider, term)));
    if (!active || searchId !== request) return;

    const pages = settled.flatMap(page => page.status === "fulfilled" ? [page.value] : []);
    const seen = new Set<string>();
    const maxLen = Math.max(0, ...pages.map(page => page.length));
    for (let row = 0; row < maxLen; row++) {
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
        native.showToast?.(
            failed.length ? "GIF search failed. Please check your network or selected providers." : "No matching GIFs found.",
            "info",
        );
        return;
    }

    const first = results[0];
    ui.modals.confirm({
        title: term ? `GIF Search · ${term}` : "Trending GIFs",
        body: `${results.length} results from ${chosen.map(p => providerOptions.find(o => o.value === p)?.label ?? p).join(", ")}.\nTop result: ${first.title}\n${first.url}`,
        confirmText: "Copy GIF Link",
        onConfirm() {
            if (!active || searchId !== request) return;
            registerShare(first, term);
            native.copyToClipboard?.(first.url);
            native.showToast?.("Copied GIF link to clipboard.", "success");
        },
    });
}

const settings = definePluginSettings({
    provider: {
        type: OptionType.COMPONENT,
        description: "Select GIF providers (Tenor, Giphy, Klipy) and search GIFs.",
        render(): Equicord.UiNode {
            const chosen = selectedProviders();
            const current = results[Number(selected)];
            return {
                type: "stack",
                gap: 8,
                children: [
                    ...providerOptions.map(option => ({
                        type: "switch" as const,
                        id: option.value,
                        label: option.label,
                        value: chosen.includes(option.value),
                        action: option.value,
                        disabled: chosen.length === 1 && chosen[0] === option.value,
                    })),
                    { type: "divider" },
                    {
                        type: "row",
                        gap: 8,
                        children: [
                            { type: "input", id: "gif-query", value: query, placeholder: "Search GIFs (blank for trending)", action: "query" },
                            { type: "button", id: "gif-search", label: "Search", icon: "icons/MagnifyingGlass.svg", variant: "primary", action: "search", disabled: !active },
                        ],
                    },
                    ...(results.length ? [
                        {
                            type: "select" as const,
                            id: "gif-result",
                            value: selected,
                            options: results.map((item, index) => ({ label: item.title, value: String(index) })),
                            action: "select",
                        },
                        {
                            type: "row" as const,
                            gap: 8,
                            children: [
                                { type: "button" as const, id: "gif-copy", label: "Copy link", icon: "icons/Copy.svg", action: "copy" },
                                { type: "button" as const, id: "gif-open", label: "Open GIF", icon: "icons/LinkExternalSmall.svg", variant: "secondary" as const, action: "open" },
                            ],
                        },
                    ] : []),
                    ...(current ? [{ type: "text" as const, text: current.url, color: "muted" as const }] : []),
                ],
            };
        },
        onAction(action: string, value?: string) {
            const option = providerOptions.find(p => p.value === action);
            if (option) {
                const next = new Set(selectedProviders());
                if (value === "true") next.add(option.value);
                else next.delete(option.value);
                if (next.size) storage.set("provider", [...next]);
                return;
            }
            if (!active) return;
            if (action === "query") {
                query = value ?? "";
                return;
            }
            if (action === "search") {
                void runSearch(query.trim());
                return;
            }
            if (action === "select" && value != null && results[Number(value)]) {
                selected = value;
                return;
            }
            const item = results[Number(selected)];
            if (!item) return;
            if (action === "open") {
                registerShare(item, query.trim());
                native.openExternal?.(item.url);
            } else if (action === "copy") {
                registerShare(item, query.trim());
                native.copyToClipboard?.(item.url);
                native.showToast?.("Copied GIF link to clipboard.", "success");
            }
        },
    },
});

definePlugin({
    name: "GifProviderSwitcher",
    description: "Allows you to use Tenor or Giphy GIF search instead of Klipy",
    tags: ["Media", "Chat", "Emotes"],
    authors: [
        { name: "Lunascape", id: "383365021415243776" },
        { name: "V", id: "343383572805058560" },
    ],
    settings,

    start() {
        active = true;
    },

    stop() {
        active = false;
        searchId++;
        results = [];
        selected = "0";
        query = "";
    },

    commands: [
        {
            name: "gifsearch",
            usage: "/gifsearch [search term]",
            description: "Search selected GIF providers, or browse trending GIFs",
            execute(ctx) {
                query = ctx.rawArgs.trim();
                void runSearch(query);
                return { cancel: true };
            },
        },
        {
            name: "tenor",
            usage: "/tenor <search term>",
            description: "Search Tenor for GIFs",
            execute(ctx) {
                query = ctx.rawArgs.trim();
                void runSearch(query, ["tenor"]);
                return { cancel: true };
            },
        },
    ],
});

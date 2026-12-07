const { OptionType, definePlugin, definePluginSettings, gateway, stores, storage, native } = equicord;

const FilterMode = {
    Whitelist: 0,
    Blacklist: 1,
} as const;

interface IgnoredActivity {
    id: string;
    name: string;
    type: number;
}

const IDS_KEY = "idsList";
let active = false;

function getIdsRaw(): string {
    const stored = storage.get<string>(IDS_KEY, "");
    return typeof stored === "string" ? stored : "";
}

function parseIds(): Set<string> {
    return new Set(getIdsRaw().split(",").map(s => s.trim()).filter(Boolean));
}

function isActivityTypeIgnored(type: number, appId?: string): boolean {
    if (appId && parseIds().has(appId)) {
        return Number(settings.store.listMode) === FilterMode.Blacklist;
    }
    switch (type) {
        case 0: return Boolean(settings.store.ignorePlaying);
        case 1: return Boolean(settings.store.ignoreStreaming);
        case 2: return Boolean(settings.store.ignoreListening);
        case 3: return Boolean(settings.store.ignoreWatching);
        case 5: return Boolean(settings.store.ignoreCompeting);
        default: return false;
    }
}

function isActivityIgnored(act: Record<string, any>): boolean {
    const type = typeof act?.type === "number" ? act.type : -1;
    const appId = typeof act?.application_id === "string" ? act.application_id : undefined;

    if (isActivityTypeIgnored(type, appId)) return true;

    const ignored = Array.isArray(settings.store.ignoredActivities)
        ? (settings.store.ignoredActivities as IgnoredActivity[])
        : [];
    if (appId != null) {
        const isInIgnored = ignored.some(a => a?.id === appId);
        if (isInIgnored) {
            return !(Number(settings.store.listMode) === FilterMode.Whitelist && parseIds().has(appId));
        }
    }
    return false;
}

function recalculateActivities(): void {
    if (!active) return;
    const st = stores.status();
    const status = st?.status || "online";
    const filtered = (Array.isArray(st?.activities) ? st.activities : []).filter(a => !isActivityIgnored(a));
    gateway.send(3, {
        status,
        since: status === "idle" ? Date.now() : null,
        activities: filtered,
        afk: status === "idle",
    });
}

const settings = definePluginSettings({
    importCustomRPC: {
        type: OptionType.COMPONENT,
        description: "Import the application id of the CustomRPC plugin to the filter list",
        render(): Equicord.UiNode {
            return {
                type: "stack",
                gap: 6,
                children: [
                    { type: "text", text: "Import the application id of the CustomRPC plugin to the filter list, or reapply the active presence filter.", color: "muted" },
                    {
                        type: "row",
                        gap: 8,
                        children: [
                            { type: "button", id: "recalc", label: "Reapply Filter", icon: "icons/Refresh.svg", variant: "secondary", action: "recalc", disabled: !active },
                        ],
                    },
                ],
            };
        },
        onAction(action: string) {
            if (action === "recalc" && active) {
                recalculateActivities();
                native.showToast?.("IgnoreActivities: presence filter reapplied", "success");
            }
        },
    },
    listMode: {
        type: OptionType.SELECT,
        description: "Change the mode of the filter list",
        options: [
            { label: "Whitelist", value: FilterMode.Whitelist, default: true },
            { label: "Blacklist", value: FilterMode.Blacklist },
        ],
        onChange: recalculateActivities,
    },
    idsList: {
        type: OptionType.COMPONENT,
        description: "Comma separated list of activity IDs to filter",
        render(): Equicord.UiNode {
            return {
                type: "stack",
                gap: 6,
                children: [
                    {
                        type: "heading",
                        title: "Filter List",
                        description: "Comma separated list of activity IDs to filter (Useful for filtering specific RPC activities and CustomRPC)",
                    },
                    {
                        type: "input",
                        id: "ids-list",
                        value: getIdsRaw(),
                        placeholder: "235834946571337729, 343383572805058560",
                        action: "set-ids",
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-ids" && typeof value === "string") {
                const ids = Array.from(new Set(value.split(",").map(id => id.trim()).filter(Boolean)));
                storage.set(IDS_KEY, ids.join(", "));
                recalculateActivities();
            }
        },
    },
    ignorePlaying: {
        type: OptionType.BOOLEAN,
        description: "Ignore all playing activities (These are usually game and RPC activities)",
        default: false,
        onChange: recalculateActivities,
    },
    ignoreStreaming: {
        type: OptionType.BOOLEAN,
        description: "Ignore all streaming activities",
        default: false,
        onChange: recalculateActivities,
    },
    ignoreListening: {
        type: OptionType.BOOLEAN,
        description: "Ignore all listening activities (These are usually Spotify activities)",
        default: false,
        onChange: recalculateActivities,
    },
    ignoreWatching: {
        type: OptionType.BOOLEAN,
        description: "Ignore all watching activities",
        default: false,
        onChange: recalculateActivities,
    },
    ignoreCompeting: {
        type: OptionType.BOOLEAN,
        description: "Ignore all competing activities (These are normally special game activities)",
        default: false,
        onChange: recalculateActivities,
    },
    ignoredActivities: {
        type: OptionType.CUSTOM,
        default: [] as IgnoredActivity[],
        description: "",
        onChange: recalculateActivities,
    },
});

definePlugin({
    name: "IgnoreActivities",
    description: "Ignore activities from showing up on your status ONLY. You can configure which ones are specifically ignored from the Registered Games and Activities tabs, or use the general settings below",
    tags: ["Activity", "Privacy", "Customisation"],
    authors: [
        { name: "Nuckyz", id: "235834946571337729" },
        { name: "Cookie", id: "721853658941227088" },
    ],
    settings,

    start() {
        active = true;
    },

    stop() {
        active = false;
    },

    gatewaySendBefore: {
        PRESENCE_UPDATE(d: Record<string, any>) {
            if (!Array.isArray(d?.activities) || d.activities.length === 0) return;
            const kept = d.activities.filter((act: Record<string, any>) => !isActivityIgnored(act));
            if (kept.length !== d.activities.length) {
                d.activities = kept;
                return d;
            }
        },
    },
});

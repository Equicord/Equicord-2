const { OptionType, definePlugin, definePluginSettings, gateway, stores, storage, native } = equicord;

interface RpcProfile {
    id: string;
    label: string;
    appID?: string;
    appName?: string;
    details?: string;
    state?: string;
    type?: number;
    streamLink?: string;
    startTime?: number;
    endTime?: number;
    imageBig?: string;
    imageBigTooltip?: string;
    imageSmall?: string;
    imageSmallTooltip?: string;
    buttonOneText?: string;
    buttonOneURL?: string;
    buttonTwoText?: string;
    buttonTwoURL?: string;
    partySize?: number;
    partyMaxSize?: number;
}

function getProfiles(): RpcProfile[] {
    const list = storage.get<RpcProfile[]>("profiles", []);
    return Array.isArray(list) ? list : [];
}

function getSelectedId(): string {
    return storage.get<string>("selectedProfileId", "");
}

function getActiveProfile(): RpcProfile | undefined {
    const list = getProfiles();
    const sel = getSelectedId();
    return list.find(p => p.id === sel) ?? list[0];
}

function buildActivity(profile: RpcProfile | undefined): Record<string, any> | null {
    if (!profile || !profile.appName) return null;
    const act: Record<string, any> = {
        name: profile.appName,
        type: typeof profile.type === "number" ? profile.type : 0,
    };
    if (profile.appID) act.application_id = profile.appID;
    if (profile.details) act.details = profile.details;
    if (profile.state) act.state = profile.state;
    if (profile.type === 1 && profile.streamLink) act.url = profile.streamLink;
    if (profile.startTime || profile.endTime) {
        act.timestamps = {};
        if (profile.startTime) act.timestamps.start = profile.startTime;
        if (profile.endTime) act.timestamps.end = profile.endTime;
    }
    const assets: Record<string, string> = {};
    if (profile.imageBig) assets.large_image = profile.imageBig;
    if (profile.imageBigTooltip) assets.large_text = profile.imageBigTooltip;
    if (profile.imageSmall) assets.small_image = profile.imageSmall;
    if (profile.imageSmallTooltip) assets.small_text = profile.imageSmallTooltip;
    if (Object.keys(assets).length > 0) act.assets = assets;
    if (profile.partySize && profile.partyMaxSize) {
        act.party = { size: [profile.partySize, profile.partyMaxSize] };
    }
    const buttons: string[] = [];
    const buttonUrls: string[] = [];
    if (profile.buttonOneText && profile.buttonOneURL) {
        buttons.push(profile.buttonOneText);
        buttonUrls.push(profile.buttonOneURL);
    }
    if (profile.buttonTwoText && profile.buttonTwoURL) {
        buttons.push(profile.buttonTwoText);
        buttonUrls.push(profile.buttonTwoURL);
    }
    if (buttons.length > 0) {
        act.buttons = buttons;
        act.metadata = { button_urls: buttonUrls };
    }
    return act;
}

function pushPresence(): void {
    const st = stores.status();
    const existing = Array.isArray(st?.activities) ? st.activities.filter(a => a?.id !== "equicord-custom-rpc") : [];
    const act = settings.store.enablePresence ? buildActivity(getActiveProfile()) : null;
    const activities = act ? [...existing, act] : existing;
    gateway.send(3, {
        status: st?.status || "online",
        since: null,
        activities,
        afk: false,
    });
}

const settings = definePluginSettings({
    enablePresence: {
        type: OptionType.BOOLEAN,
        description: "Whether to show the presence",
        default: true,
        onChange() {
            pushPresence();
        },
    },
    config: {
        type: OptionType.COMPONENT,
        description: "Configure CustomRPC profiles",
        render(): Equicord.UiNode {
            const prof = getActiveProfile();
            const children: Equicord.UiNode[] = [
                {
                    type: "text",
                    text: prof?.appName
                        ? `Active profile: ${prof.label || prof.appName} (${prof.details || "no details"})`
                        : "No CustomRPC profile configured yet. Use /rpc set <name> | <details> | <state> or click Quick Setup.",
                    color: prof?.appName ? "text" : "muted",
                },
                {
                    type: "row",
                    gap: 8,
                    children: [
                        { type: "button", id: "push", label: "Apply Presence", variant: "primary", action: "push" },
                        { type: "button", id: "clear", label: "Clear Profile", variant: "danger", action: "clear" },
                    ],
                },
            ];
            return { type: "stack", gap: 8, children };
        },
        onAction(action: string) {
            if (action === "push") {
                pushPresence();
                native.showToast?.("CustomRPC: presence applied");
            } else if (action === "clear") {
                storage.set("profiles", []);
                storage.set("selectedProfileId", "");
                pushPresence();
                native.showToast?.("CustomRPC: profile cleared");
            }
        },
    },
});

definePlugin({
    name: "CustomRPC",
    description: "Add a fully customisable Rich Presence (Game status) to your Discord profile",
    tags: ["Activity", "Customisation"],
    authors: [
        { name: "Captain", id: "347366054806159360" },
        { name: "AutumnVN", id: "393694671383166998" },
        { name: "nin0dev", id: "1395533040914141235" },
        { name: "c0nnorgg", id: "1088882977985003620" },
    ],
    settings,

    gatewaySendBefore: {
        PRESENCE_UPDATE(d: Record<string, any>) {
            if (!settings.store.enablePresence) return;
            const act = buildActivity(getActiveProfile());
            if (!act) return;
            const list = Array.isArray(d.activities) ? [...d.activities] : [];
            if (!list.some(a => a?.name === act.name && a?.type === act.type)) {
                list.push(act);
                d.activities = list;
                return d;
            }
        },
    },

    commands: [
        {
            name: "rpc",
            description: "Set or clear your CustomRPC profile (usage: /rpc set Name | Details | State or /rpc clear)",
            usage: "/rpc set <name> | [details] | [state] | /rpc clear",
            execute(ctx) {
                const raw = ctx.rawArgs.trim();
                if (!raw || raw.toLowerCase() === "status") {
                    const prof = getActiveProfile();
                    return {
                        reply: prof?.appName
                            ? `CustomRPC (${settings.store.enablePresence ? "enabled" : "disabled"}): ${prof.appName}${prof.details ? ` — ${prof.details}` : ""}`
                            : "CustomRPC: no active profile.",
                    };
                }
                if (raw.toLowerCase() === "clear") {
                    storage.set("profiles", []);
                    storage.set("selectedProfileId", "");
                    pushPresence();
                    return { reply: "CustomRPC profile cleared." };
                }
                const setRaw = raw.replace(/^set\s+/i, "");
                const [appName, details, state] = setRaw.split("|").map(s => s.trim());
                if (!appName) return { reply: "Usage: /rpc set <name> | [details] | [state]" };
                const profile: RpcProfile = {
                    id: "default",
                    label: appName,
                    appName,
                    details: details || undefined,
                    state: state || undefined,
                    type: 0,
                };
                storage.set("profiles", [profile as unknown as Equicord.Json]);
                storage.set("selectedProfileId", "default");
                pushPresence();
                return { reply: `CustomRPC updated: ${appName}${details ? ` — ${details}` : ""}` };
            },
        },
    ],
});

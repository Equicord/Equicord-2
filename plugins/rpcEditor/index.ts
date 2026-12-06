const { OptionType, definePlugin, definePluginSettings, dataStore, messages } = equicord;

const APP_IDS_KEY = "RPCEditor_appIds";

interface RpcRule {
    appId: string;
    newName?: string;
    newType?: number;
}

let rules: RpcRule[] = [];

const settings = definePluginSettings({
    replacedAppIds: {
        type: OptionType.COMPONENT,
        description: "Configure RPC application ID overrides",
        render(): Equicord.UiNode {
            return {
                type: "text",
                text: `${rules.length} RPCEditor override rule(s). Use /rpcedit <appId> <newName> [type] to add one.`,
                color: "muted",
            };
        },
    },
});

definePlugin({
    name: "RPCEditor",
    description: "Edit the type and content of any Rich Presence",
    tags: ["Customisation"],
    authors: [
        { name: "nyako", id: "118437263754395652" },
        { name: "nin0dev", id: "1395533040914141235" },
    ],
    settings,

    async start() {
        const saved = await dataStore.get<RpcRule[]>(APP_IDS_KEY);
        if (Array.isArray(saved)) rules = saved;
    },

    gatewaySendBefore: {
        PRESENCE_UPDATE(d: Record<string, any>) {
            if (!Array.isArray(d?.activities) || rules.length === 0) return;
            let changed = false;
            for (const act of d.activities) {
                const rule = rules.find(r => r.appId && String(act?.application_id) === r.appId);
                if (!rule) continue;
                if (rule.newName) {
                    act.name = rule.newName;
                    changed = true;
                }
                if (typeof rule.newType === "number") {
                    act.type = rule.newType;
                    changed = true;
                }
            }
            if (changed) return d;
        },
    },

    commands: [
        {
            name: "rpcedit",
            description: "Override the display name and type of an outgoing RPC application ID",
            usage: "/rpcedit <appId> <newName|clear> [type]",
            execute(ctx) {
                const appId = (ctx.args[0] || "").trim();
                const nameOrClear = (ctx.args[1] || "").trim();
                if (!appId || !nameOrClear) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /rpcedit <appId> <newName|clear> [type]");
                    return { cancel: true };
                }
                if (nameOrClear.toLowerCase() === "clear") {
                    rules = rules.filter(r => r.appId !== appId);
                    void dataStore.set(APP_IDS_KEY, rules);
                    messages.sendBotMessage(ctx.channelId, `Cleared RPCEditor rule for ${appId}.`);
                    return { cancel: true };
                }
                const maybeType = ctx.args[2] !== undefined ? Number(ctx.args[2]) : undefined;
                rules = [...rules.filter(r => r.appId !== appId), { appId, newName: nameOrClear, newType: Number.isFinite(maybeType) ? maybeType : undefined }];
                void dataStore.set(APP_IDS_KEY, rules);
                messages.sendBotMessage(ctx.channelId, `RPCEditor: ${appId} -> "${nameOrClear}"`);
                return { cancel: true };
            },
        },
    ],
});

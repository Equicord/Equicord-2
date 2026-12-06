const { definePlugin, messages } = equicord;

const CODES_URL = "https://raw.githubusercontent.com/facebook/react/v18.3.1/scripts/error-codes/codes.json";
let errorCodes: Record<string, string> | null = null;

async function ensureCodes(): Promise<Record<string, string> | null> {
    if (errorCodes) return errorCodes;
    try {
        const res = await fetch(CODES_URL);
        if (res.ok) {
            errorCodes = await res.json();
        }
    } catch {
        // offline or unreachable
    }
    return errorCodes;
}

definePlugin({
    name: "ReactErrorDecoder",
    description: 'Replaces "Minified React Error" with the actual error.',
    tags: ["Developers"],
    authors: [
        { name: "Cynosphere", id: "150745989836308480" },
        { name: "maisy", id: "257109471589957632" },
    ],

    stop() {
        errorCodes = null;
    },

    commands: [
        {
            name: "reacterror",
            description: "Decode a Minified React Error code (usage: /reacterror <code> [arg1 ...])",
            execute(ctx) {
                const code = ctx.args[0];
                if (!code) {
                    messages.sendBotMessage(ctx.channelId, "Usage: `/reacterror <code> [args...]`");
                    return { cancel: true };
                }
                const extraArgs = ctx.args.slice(1);
                void ensureCodes().then(codes => {
                    const tpl = codes?.[code];
                    if (!tpl) {
                        messages.sendBotMessage(ctx.channelId, `Unknown React error code #${code}.`);
                        return;
                    }
                    let idx = 0;
                    const decoded = tpl.replace(/%s/g, () => extraArgs[idx++] ?? "%s");
                    messages.sendBotMessage(ctx.channelId, `React Error #${code}: ${decoded}`);
                });
                return { cancel: true };
            },
        },
    ],
});

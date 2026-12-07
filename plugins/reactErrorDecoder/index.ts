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

function parseErrorInput(rawArgs: string, args: readonly string[]): { code: string; extraArgs: string[]; } | null {
    const first = args[0]?.trim();
    if (!first) return null;
    if (/^https?:\/\//i.test(first)) {
        try {
            const url = new URL(first);
            const fromQuery = url.searchParams.get("invariant");
            const pathCode = url.pathname.match(/\/errors\/(\d+)/)?.[1];
            const code = fromQuery || pathCode;
            if (code) {
                const urlArgs = url.searchParams.getAll("args[]");
                return { code, extraArgs: urlArgs.length ? urlArgs : args.slice(1) };
            }
        } catch {
            // fall through
        }
    }
    const cleanCode = first.replace(/^#/, "");
    return { code: cleanCode, extraArgs: args.slice(1) };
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
            description: "Decode a Minified React Error code or react.dev/errors URL",
            usage: "/reacterror <code|url> [args...]",
            execute(ctx) {
                const parsed = parseErrorInput(ctx.rawArgs, ctx.args);
                if (!parsed) {
                    messages.sendBotMessage(ctx.channelId, "Usage: `/reacterror <code|url> [args...]`");
                    return { cancel: true };
                }
                const { code, extraArgs } = parsed;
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

const { definePlugin, stores, messages } = equicord;

const visits = new Map<string, number>();

definePlugin({
    name: "FrequentQuickSwitcher",
    description: "Rewrites and filters the quick switcher results to be your most frequent channels",
    tags: ["Shortcuts", "Servers"],
    authors: [{ name: "Samwich", id: "976176454511509554" }],

    stop() {
        visits.clear();
    },

    onBeforeMessageSend(channelId: string) {
        if (channelId) visits.set(channelId, (visits.get(channelId) ?? 0) + 1);
    },

    commands: [
        {
            name: "topchannels",
            description: "List your most frequently messaged channels in this session",
            execute(ctx) {
                const top = Array.from(visits.entries()).sort((a, b) => b[1] - a[1]).slice(0, 10);
                if (!top.length) {
                    messages.sendBotMessage(ctx.channelId, "No frequent channels recorded yet.");
                    return { cancel: true };
                }
                const lines = top.map(([cid, n], i) => {
                    const ch = stores.channel(cid);
                    return `${i + 1}. #${ch?.name || cid} (${n} msg(s))`;
                });
                messages.sendBotMessage(ctx.channelId, `Most frequent channels:\n${lines.join("\n")}`);
                return { cancel: true };
            },
        },
    ],
});

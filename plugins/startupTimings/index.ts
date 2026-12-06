const { definePlugin, messages } = equicord;

let startedAt = 0;
let readyAt = 0;

definePlugin({
    name: "StartupTimings",
    description: "Adds Startup Timings to the Settings menu",
    tags: ["Developers"],
    authors: [{ name: "Megumin", id: "545581357812678656" }],

    start() {
        startedAt = Date.now();
    },

    stop() {
        startedAt = 0;
        readyAt = 0;
    },

    gateway: {
        READY() {
            if (!readyAt) readyAt = Date.now();
        },
    },

    commands: [
        {
            name: "timings",
            description: "Show Equicord startup and gateway READY timings",
            execute(ctx) {
                const now = Date.now();
                const readyDelta = readyAt && startedAt ? `${readyAt - startedAt} ms` : "pending";
                const uptime = startedAt ? `${Math.round((now - startedAt) / 1000)} s` : "0 s";
                messages.sendBotMessage(
                    ctx.channelId,
                    `Startup Timings:\n- Gateway READY: ${readyDelta}\n- Plugin uptime: ${uptime}`
                );
                return { cancel: true };
            },
        },
    ],
});

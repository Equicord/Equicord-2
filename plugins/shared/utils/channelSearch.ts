import { ChannelStore } from "@api/Stores";
import { openModal } from "@utils/modal";
import { openChannel, showToast } from "@utils/native";

const filters = [
    "includeNsfw", "repliedToMessageId", "repliedToUserId", "mentionsRoleId", "mentionEveryone",
    "embedType", "embedProvider", "commandId", "commandName", "slop",
];
const pageSize = 25;
const searchIcon = "icons/MagnifyingGlass.svg";
const filterLabels: Record<string, string> = {
    includeNsfw: "Include age-restricted channels",
    repliedToMessageId: "Replies to a message",
    repliedToUserId: "Replies to a user",
    mentionsRoleId: "Mentions a role",
    mentionEveryone: "Mentions everyone",
    embedType: "Type of embed",
    embedProvider: "Embed provider",
    commandId: "Command ID",
    commandName: "Command name",
    slop: "Distance between search terms",
};

const filterValues: Record<string, string[]> = {
    includeNsfw: ["true", "false"], mentionEveryone: ["true", "false"],
    embedType: ["image", "video", "gif", "sound", "article"],
};

function suggestions(input: string) {
    const token = input.split(/\s/).at(-1)?.toLowerCase();
    if (!token) return [];
    const [prefix, value] = token.split(":");
    if (value === undefined) return filters.filter(key => key.toLowerCase().startsWith(prefix)).map(key => key + ":");
    const key = filters.find(key => key.toLowerCase() === prefix);
    if (!key) return [];
    return (filterValues[key] ?? []).filter(item => item.startsWith(value) && item !== value).map(item => key + ":" + item);
}

function parseSearch(text: string) {
    const query: Record<string, string | boolean | number> = {};
    const content: string[] = [];
    for (const token of text.trim().split(/\s+/)) {
        const separator = token.indexOf(":");
        const name = separator > 0 && filters.find(key => key.toLowerCase() === token.slice(0, separator).toLowerCase());
        if (!name) {
            content.push(token);
            continue;
        }
        const key = name.replace(/[A-Z]/g, c => "_" + c.toLowerCase());
        const raw = token.slice(separator + 1);
        if (!raw) throw new Error("Missing value for " + name);
        if (name === "includeNsfw" || name === "mentionEveryone") {
            if (!/^(true|false)$/i.test(raw)) throw new Error(name + " requires true or false.");
            query[key] = raw.toLowerCase() === "true";
        } else if (name === "slop") {
            if (!/^(?:[0-9]|[1-9][0-9]|100)$/.test(raw)) throw new Error("Slop must be between 0 and 100.");
            query[key] = Number(raw);
        } else {
            if (name.endsWith("Id") && !/^\d{17,20}$/.test(raw)) throw new Error(name + " requires a Discord ID.");
            query[key] = raw;
        }
    }
    if (content.join(" ")) query.content = content.join(" ");
    return query;
}

let panel: Equicord.CustomModalHandle | undefined;

export function closeSearch() {
    panel?.close();
    panel = undefined;
}

export function search(channelId?: string | null, expectedMount?: string) {
    const channel = channelId && ChannelStore.getChannel(channelId);
    if (!channel) return showToast?.("Open a channel first.", "warning");
    const guild = channel.guild_id;
    const readSidebarMount = () => equicord.native.getComposerState?.(channel.id, true)?.sidebarMount;
    const sidebarMount = readSidebarMount();
    if (expectedMount !== undefined && sidebarMount !== expectedMount) return;
    panel?.close();
    let input = "";
    let submitted = "";
    let busy = false;
    let status = "";
    let hits: readonly Equicord.MessageSearchHit[] = [];
    let offset = 0;
    let total = 0;

    function listRow(label: string, detail: string, action: string, buttonLabel: string): Equicord.UiNode {
        return {
            type: "row", hover: true, align: "center", gap: 10, paddingX: 10, paddingY: 6, minHeight: 38, radius: 5,
            children: [
                { type: "icon", icon: searchIcon, size: 16, color: "muted" },
                { type: "stack", gap: 2, flexGrow: 1, children: [
                    { type: "text", text: label, size: 14, weight: 500 },
                    { type: "text", text: detail, size: 12, color: "muted" },
                ] },
                { type: "button", id: action, action, label: buttonLabel, tooltip: label, size: "small", variant: "secondary" },
            ],
        };
    }

    function body(): Equicord.UiNode {
        const children: Equicord.UiNode[] = [{
            type: "row", align: "center", gap: 8, children: [
                { type: "stack", flexGrow: 1, minWidth: 0, children: [
                    { type: "input", id: "query", action: "query", value: input, placeholder: "Search messages" },
                ] },
                { type: "button", id: "search", action: "search", label: "Search", icon: searchIcon, variant: "secondary", disabled: busy || !input.trim() },
            ],
        }];
        const matches = input.trim() !== submitted ? suggestions(input) : [];
        const showResults = hits.length > 0 && !matches.length;
        const entries = showResults
            ? hits.map(hit => listRow(
                hit.author?.username ?? "Message",
                hit.content?.replace(/\s+/g, " ").slice(0, 90) || hit.attachments?.[0]?.filename?.slice(0, 90) || "Open message",
                "jump:" + hit.id,
                "Open",
            ))
            : (matches.length ? matches : !input.trim() ? filters.map(filter => filter + ":") : [])
                .map(token => listRow(filterLabels[token.split(":")[0]], token, (matches.length ? "complete:" : "filter:") + token, "Add"));
        if (entries.length) children.push(
            { type: "divider" },
            { type: "text", text: showResults ? "Messages" : "Search filters", color: "muted", size: 12, weight: 600 },
            { type: "scroll", id: showResults ? "better-search-results" : "better-search-filters",
                height: Math.min(showResults ? 312 : 232, entries.length * 46 + 4), gap: 2, children: entries },
        );
        if (busy || status) children.push({ type: "row", align: "center", gap: 8, children: [
            { type: "text", text: busy ? "Searching…" : status, color: "muted", flexGrow: 1 },
            ...(offset ? [{ type: "button", id: "prev", action: "prev", label: "Previous", size: "small", variant: "secondary", disabled: busy || input.trim() !== submitted } as const] : []),
            ...(offset + pageSize < total && offset < 5000 ? [{ type: "button", id: "next", action: "next", label: "Next", size: "small", variant: "secondary", disabled: busy || input.trim() !== submitted } as const] : []),
        ] });
        return { type: "stack", gap: 8, children };
    }

    const modal: Equicord.CustomModalHandle = openModal({
        title: channel.name ? "Search " + channel.name : "Search this conversation", body: body(),
        async onAction(action, value) {
            if (panel !== modal) return;
            if (action === "query" && typeof value === "string") {
                input = value;
                modal.update({ body: body() });
                return;
            }
            if (busy) return;
            if (action.startsWith("complete:")) {
                const choice = action.slice(9);
                if (!suggestions(input).includes(choice)) return;
                input = input.replace(/\S+$/, choice + (choice.endsWith(":") ? "" : " "));
                modal.update({ body: body() });
                return;
            }
            if (action.startsWith("filter:")) {
                const token = action.slice(7);
                if (!filters.some(filter => token === filter + ":")) return;
                input = token;
                modal.update({ body: body() });
                return;
            }
            if (action.startsWith("jump:")) {
                const hit = hits.find(h => h.id === action.slice(5));
                if (!hit) return;
                if (sidebarMount) {
                    if (readSidebarMount() !== sidebarMount) {
                        status = "The sidebar changed. Reopen search from the channel you want.";
                    } else if (equicord.composer.jumpToMessage(channel.id, hit.id, sidebarMount)) {
                        modal.close();
                        return;
                    } else {
                        busy = true;
                        let dispatched = false;
                        try {
                            dispatched = await equicord.composer.jumpToMessageAsync(channel.id, hit.id, sidebarMount);
                        } catch {
                            // Keep the result list open if the host refuses the jump.
                        } finally {
                            busy = false;
                        }
                        if (panel !== modal) return;
                        if (dispatched) {
                            modal.close();
                            return;
                        }
                        status = readSidebarMount() !== sidebarMount
                            ? "The sidebar changed. Reopen search from the channel you want."
                            : "This message could not be opened in the sidebar.";
                    }
                    modal.update({ body: body() });
                    return;
                }
                if (openChannel?.(hit.channel_id, guild ?? null, hit.id)) modal.close();
                return;
            }
            if (!["search", "next", "prev"].includes(action)) return;
            const start = action === "search" ? 0 : offset + (action === "next" ? pageSize : -pageSize);
            if (action !== "search" && input.trim() !== submitted) return;
            if (start < 0 || start > 5000 || (start && start >= total)) return;
            const text = action === "search" ? input.trim() : submitted;
            let query;
            try {
                if (!text) throw new Error("Enter a search term or filter.");
                query = parseSearch(text);
            } catch (error) {
                showToast?.(String(error), "warning");
                return;
            }
            if (action === "search") {
                hits = [];
                offset = total = 0;
            }
            busy = true;
            modal.update({ body: body() });
            try {
                const results = await equicord.messages.searchChannel(channel.id, {
                    guildId: guild, query, offset: start, limit: pageSize,
                });
                if (panel !== modal) return;
                if (results.status === "indexing") {
                    status = "Discord is indexing messages. Try again shortly.";
                    return;
                }
                hits = results.hits;
                submitted = text;
                offset = start;
                total = results.total;
                status = total ? `${offset + 1}–${Math.min(offset + pageSize, total)} of ${total}` : "No matches.";
            } catch {
                status = "Search failed. Check your filters and try again.";
            } finally {
                busy = false;
                if (panel === modal) modal.update({ body: body() });
            }
        },
        onClose() {
            if (panel === modal) panel = undefined;
        },
    });
    panel = modal;
}

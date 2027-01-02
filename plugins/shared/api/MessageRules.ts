import { addGatewayListener } from "@api/Gateway";
import { refreshMessageAccessories } from "@api/MessageAccessories";
import { log } from "@utils/Logger";

// Phoenix drops per-message rules (tables, bodies, code tokens, inline styles and link
// tooltips) when the account changes or channel access may have changed. These are the
// events it checks. Accessory rows are not redrawn by them, so the owner redraws its rows.
const ACCESS_EVENTS = [
    "READY",
    "GUILD_DELETE", "GUILD_UPDATE", "GUILD_ROLE_CREATE", "GUILD_ROLE_UPDATE", "GUILD_ROLE_DELETE",
    "CHANNEL_DELETE", "CHANNEL_UPDATE",
    "THREAD_DELETE", "THREAD_LIST_SYNC", "THREAD_MEMBER_UPDATE", "THREAD_MEMBERS_UPDATE", "THREAD_UPDATE",
    "RELATIONSHIP_ADD", "RELATIONSHIP_UPDATE", "RELATIONSHIP_REMOVE",
] as const;

export interface NativeRuleSet<T> {
    /** True once Phoenix reported the renderer unavailable on this platform or build. */
    readonly unavailable: boolean;
    /** Register or replace a rule. Returns false when Phoenix rejected it, leaving the native row as is. */
    set(id: string, rule: T): boolean;
    has(id: string): boolean;
    delete(id: string): void;
    /** Forget rules Phoenix already dropped, without removing them again. */
    forget(matches?: (id: string) => boolean): void;
    dispose(): void;
}

/**
 * Track native rendering rules registered from rendered message rows. An unchanged rule
 * is not registered again, the most recently set rules are kept within `limit`, and rules
 * Phoenix retires are registered again when the row next renders.
 * `scope` is "message" for per-message rules and "account" for user mention rules.
 */
export function createNativeRuleSet<T>({ owner, limit, scope, add }: {
    owner: string;
    limit: number;
    scope: "message" | "account";
    add(id: string, rule: T): () => void;
}): NativeRuleSet<T> {
    const rules = new Map<string, { key: string; dispose: () => void; }>();
    let unavailable = false;
    let pending: ReturnType<typeof setTimeout> | undefined;

    const forget = (matches?: (id: string) => boolean) => {
        if (!matches) return rules.clear();
        for (const id of [...rules.keys()]) if (matches(id)) rules.delete(id);
    };
    const expire = () => {
        if (!rules.size) return;
        rules.clear();
        if (scope !== "message" || pending !== undefined) return;
        pending = setTimeout(() => {
            pending = undefined;
            refreshMessageAccessories();
        }, 0);
    };
    const stops = (scope === "message" ? ACCESS_EVENTS : ["READY"] as const)
        .map(event => addGatewayListener(event, expire));

    const remove = (id: string) => {
        rules.get(id)?.dispose();
        rules.delete(id);
    };

    return {
        get unavailable() { return unavailable; },
        set(id, rule) {
            if (unavailable) return false;
            const key = JSON.stringify(rule);
            const old = rules.get(id);
            rules.delete(id);
            if (old?.key === key) {
                rules.set(id, old);
                return true;
            }
            old?.dispose();
            if (rules.size >= limit) remove(rules.keys().next().value!);
            try {
                rules.set(id, { key, dispose: add(id, rule) });
                return true;
            } catch (e) {
                const message = e instanceof Error ? e.message : String(e);
                if (message.includes("unavailable")) {
                    unavailable = true;
                    log.warn(`${owner}: ${message}`);
                }
                return false;
            }
        },
        has: id => rules.has(id),
        delete: remove,
        forget,
        dispose() {
            for (const stop of stops) stop();
            if (pending !== undefined) clearTimeout(pending);
            pending = undefined;
            for (const { dispose } of rules.values()) dispose();
            rules.clear();
        },
    };
}

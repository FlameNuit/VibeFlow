// Environment of the user code. Host functions: __http(json) -> json, __log(line).
"use strict";
(() => {
    const http = globalThis.__http, log = globalThis.__log;
    const globals = JSON.parse(globalThis.__globals), code = globalThis.__code;
    for (const k of ["__http", "__log", "__globals", "__code"]) delete globalThis[k];

    const show = (v) => {
        if (typeof v === "string") return v;
        if (v instanceof Error) return v.stack ? `${v.name}: ${v.message}` : String(v);
        try { const t = JSON.stringify(v); return t === undefined ? String(v) : t; } catch { return String(v); }
    };
    const write = (...a) => log(a.map(show).join(" "));
    globalThis.console = { log: write, info: write, warn: write, error: write, debug: write };

    // Timers: the host asks for the delay of the next one, waits, then runs it.
    let timers = [], nextId = 1, now = 0;
    const add = (fn, ms, args, every) => {
        const id = nextId++;
        timers.push({ id, at: now + Math.max(0, Number(ms) || 0), fn, args, every });
        timers.sort((a, b) => a.at - b.at || a.id - b.id);
        return id;
    };
    const clear = (id) => { timers = timers.filter((t) => t.id !== id); };
    globalThis.setTimeout = (fn, ms, ...args) => add(fn, ms, args, null);
    globalThis.setInterval = (fn, ms, ...args) => add(fn, ms, args, Math.max(1, Number(ms) || 1));
    globalThis.clearTimeout = globalThis.clearInterval = clear;
    globalThis.__nextTimer = () => (timers.length ? timers[0].at - now : -1);
    globalThis.__runTimer = () => {
        const t = timers.shift();
        if (!t) return;
        now = t.at;
        if (t.every) { timers.push({ ...t, at: now + t.every }); timers.sort((a, b) => a.at - b.at || a.id - b.id); }
        t.fn(...t.args);
    };

    class Headers {
        constructor(init = {}) {
            this._m = {};
            const list = init instanceof Headers ? Object.entries(init._m) : Array.isArray(init) ? init : Object.entries(init || {});
            for (const [k, v] of list) this.set(k, v);
        }
        get(k) { const v = this._m[String(k).toLowerCase()]; return v === undefined ? null : v; }
        set(k, v) { this._m[String(k).toLowerCase()] = String(v); }
        append(k, v) { const o = this.get(k); this.set(k, o === null ? v : `${o}, ${v}`); }
        has(k) { return this.get(k) !== null; }
        delete(k) { delete this._m[String(k).toLowerCase()]; }
        forEach(f) { for (const [k, v] of Object.entries(this._m)) f(v, k, this); }
        entries() { return Object.entries(this._m)[Symbol.iterator](); }
        [Symbol.iterator]() { return this.entries(); }
    }
    class URLSearchParams {
        constructor(init = "") {
            this._l = typeof init === "string"
                ? init.replace(/^\?/, "").split("&").filter(Boolean).map((p) => { const [k, ...v] = p.split("="); return [k, v.join("=")].map((x) => decodeURIComponent(x.replace(/\+/g, " "))); })
                : (Array.isArray(init) ? init : Object.entries(init)).map(([k, v]) => [String(k), String(v)]);
        }
        append(k, v) { this._l.push([String(k), String(v)]); }
        get(k) { const e = this._l.find((x) => x[0] === k); return e ? e[1] : null; }
        set(k, v) { this._l = this._l.filter((x) => x[0] !== k); this.append(k, v); }
        has(k) { return this._l.some((x) => x[0] === k); }
        toString() { return this._l.map((p) => p.map(encodeURIComponent).join("=")).join("&"); }
    }
    globalThis.Headers = Headers;
    globalThis.URLSearchParams = URLSearchParams;

    const fetch = async (url, options = {}) => {
        const headers = new Headers(options.headers);
        let body = options.body;
        if (body instanceof URLSearchParams) {
            body = body.toString();
            if (!headers.has("content-type")) headers.set("content-type", "application/x-www-form-urlencoded");
        } else if (body !== undefined && body !== null) body = String(body);
        const r = JSON.parse(http(JSON.stringify({ url: String(url), method: options.method || "GET", headers: headers._m, body })));
        if (r.error) throw new TypeError(`fetch failed: ${r.error}`);
        return {
            ok: r.status >= 200 && r.status < 300, status: r.status, statusText: r.statusText, url: r.url, headers: new Headers(r.headers),
            text: async () => r.body, json: async () => JSON.parse(r.body),
        };
    };
    globalThis.fetch = fetch;

    const axios = async (config, extra) => {
        const c = typeof config === "string" ? { ...extra, url: config } : { ...config };
        const headers = new Headers(c.headers);
        let body = c.data;
        if (body !== undefined && typeof body !== "string" && !(body instanceof URLSearchParams)) {
            body = JSON.stringify(body);
            if (!headers.has("content-type")) headers.set("content-type", "application/json");
        }
        let url = (c.baseURL || "") + c.url;
        const query = c.params ? new URLSearchParams(c.params).toString() : "";
        if (query) url += (url.includes("?") ? "&" : "?") + query;
        const r = await fetch(url, { method: c.method, headers, body });
        const text = await r.text();
        let data = text;
        try { data = JSON.parse(text); } catch { /* not JSON */ }
        const response = { data, status: r.status, statusText: r.statusText, headers: Object.fromEntries(r.headers), config: c };
        if (!r.ok) throw Object.assign(new Error(`Request failed with status code ${r.status}`), { response });
        return response;
    };
    for (const m of ["get", "delete", "head"]) axios[m] = (url, c) => axios({ ...c, url, method: m });
    for (const m of ["post", "put", "patch"]) axios[m] = (url, data, c) => axios({ ...c, url, data, method: m });
    axios.default = axios;

    const fetchModule = Object.assign((...a) => fetch(...a), { default: fetch, Headers });
    globalThis.require = (name) => {
        if (name === "node-fetch") return fetchModule;
        if (name === "axios") return axios;
        throw new Error(`Module "${name}" is not available. Available modules: node-fetch, axios`);
    };

    for (const [k, v] of Object.entries(globals)) globalThis[k] = v;

    const done = (o) => {
        try { globalThis.__result = JSON.stringify(o); } catch (e) { globalThis.__result = JSON.stringify({ error: String(e) }); }
    };
    const fail = (e) => done({ error: e instanceof Error ? `${e.name}: ${e.message}` : show(e) });
    try {
        // The constructor parses the body alone: it cannot close the function.
        const AsyncFunction = Object.getPrototypeOf(async () => {}).constructor;
        new AsyncFunction(code)().then((v) => done({ value: v === undefined ? null : v }), fail);
    } catch (e) { fail(e); }
})();

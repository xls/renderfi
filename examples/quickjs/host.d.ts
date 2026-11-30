// host.d.ts: the globals of the QuickJS host of renderfi (examples/quickjs).
// Written by `rf_qjs_host --write-dts DIR`; do not edit. The API itself is in
// bindings/quickjs/renderfi.d.ts. Use both in a tsconfig.json with a `lib`
// without DOM (["ES2023"]).

/** Print a line on the host's output. */
declare function print(...values: unknown[]): void;

/** The output of the host (each method prints a line). */
interface Console {
    log(...values: unknown[]): void;
    info(...values: unknown[]): void;
    warn(...values: unknown[]): void;
    error(...values: unknown[]): void;
    debug(...values: unknown[]): void;
}
declare const console: Console;

/** Call callback after ms milliseconds (in a frame of the host, on the owner thread). */
declare function setTimeout(callback: (...args: any[]) => void, ms?: number, ...args: any[]): number;
/** Stop a timer of setTimeout. */
declare function clearTimeout(id: number | undefined): void;
/** Call callback every ms milliseconds. */
declare function setInterval(callback: (...args: any[]) => void, ms?: number, ...args: any[]): number;
/** Stop a timer of setInterval. */
declare function clearInterval(id: number | undefined): void;
/** Run callback as a job (a microtask): after the code that runs now, before the next frame. */
declare function queueMicrotask(callback: () => void): void;

/** The signal of an AbortController: give it to fetch to stop the request. It is a cancel group of renderfi (ui.net.createCancelGroup). */
interface AbortSignal {
    readonly aborted: boolean;
    readonly reason: unknown;
    onabort: ((event: { type: string }) => void) | null;
    addEventListener(type: "abort", listener: (event: { type: string }) => void): void;
    removeEventListener(type: "abort", listener: (event: { type: string }) => void): void;
    throwIfAborted(): void;
}
declare var AbortSignal: {
    /** A signal that ends by itself after ms milliseconds (a TimeoutError). */
    timeout(ms: number): AbortSignal;
    /** A signal that has ended already. */
    abort(reason?: unknown): AbortSignal;
};
/** Stops the work that has its signal: abort() cancels the requests (an AbortError). */
declare class AbortController {
    readonly signal: AbortSignal;
    abort(reason?: unknown): void;
}

/** The headers of a response. */
interface Headers {
    get(name: string): string | null;
    has(name: string): boolean;
}
/** The answer of fetch. The body is read already. */
interface Response {
    readonly status: number;
    readonly ok: boolean;
    readonly url: string;
    readonly headers: Headers;
    readonly bodyUsed: boolean;
    text(): Promise<string>;
    json(): Promise<any>;
    arrayBuffer(): Promise<ArrayBuffer>;
}
/** What fetch sends. */
interface RequestInit {
    method?: string;
    headers?: Record<string, string> | [string, string][];
    body?: string | ArrayBuffer | Uint8Array;
    signal?: AbortSignal;
}
/** An HTTP request (ui.net.fetch): the Promise resolves with the response, or rejects (an AbortError when its signal ended). */
declare function fetch(url: string, init?: RequestInit): Promise<Response>;

/** UTF-8 text to bytes. */
declare class TextEncoder {
    encode(text?: string): Uint8Array;
}
/** UTF-8 bytes to text. */
declare class TextDecoder {
    decode(bytes?: ArrayBuffer | Uint8Array): string;
}
/** An error with a name (AbortError, TimeoutError). */
declare class DOMException extends Error {
    constructor(message?: string, name?: string);
}

/** What a MediaQueryList tells its listeners. */
interface MediaQueryListEvent {
    readonly type: "change";
    readonly matches: boolean;
    readonly media: string;
}
/** A media query and whether it holds now, from matchMedia. It is a media signal of renderfi (ui.styles.setMediaSignal): the listeners are told once per change, after a resize or a new setting. */
interface MediaQueryList {
    readonly media: string;
    readonly matches: boolean;
    onchange: ((event: MediaQueryListEvent) => void) | null;
    addEventListener(type: "change", listener: (event: MediaQueryListEvent) => void): void;
    removeEventListener(type: "change", listener: (event: MediaQueryListEvent) => void): void;
    /** The old name of addEventListener("change", ...). */
    addListener(listener: (event: MediaQueryListEvent) => void): void;
    /** The old name of removeEventListener("change", ...). */
    removeListener(listener: (event: MediaQueryListEvent) => void): void;
}
/** Test a media query, as after @media: "(width < 600px)". A query that does not parse throws a SyntaxError that says where. */
declare function matchMedia(query: string): MediaQueryList;
/** The global object, as in a browser: window.matchMedia. */
declare const window: { matchMedia(query: string): MediaQueryList };

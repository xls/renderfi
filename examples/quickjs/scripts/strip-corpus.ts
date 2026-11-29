// The corpus of the type stripper: tricky TypeScript. The headless test
// (rf_qjs_host --test) strips this file, checks that every line stays where
// it was, and runs it: each check() below must hold in the JavaScript.
// A failed check throws with its line.

import { type Helper, double } from "./strip-helper.ts";
import type { Shape } from "./strip-helper.ts";
import { Point } from "./strip-helper.ts";

function check(ok: boolean, what: string): asserts ok {
    if (!ok) throw new Error("corpus: " + what);
}

// annotations on variables, parameters and returns
let count: number = 1;
const names: string[] = ["a", "b"];
let maybe: string | undefined;
const map: Map<string, Array<number>> = new Map<string, Array<number>>();
map.set("x", [1, 2]);
check(map.get("x")!.length === 2, "generic call and non-null assertion");
let definite!: number;
definite = 3;
check(definite === 3, "definite assignment");

function add(a: number, b: number = 2, ...rest: number[]): number {
    return a + b + rest.reduce((s: number, x: number): number => s + x, 0);
}
check(add(1) === 3 && add(1, 1, 1, 1) === 4, "params, defaults, rest, typed arrow");

function opt(x?: number): number {
    return x ?? 7;
}
check(opt() === 7 && opt(1) === 1, "optional parameter");

// generics
function first<T>(xs: T[]): T | undefined {
    return xs[0];
}
check(first<string>(names) === "a", "generic function and explicit type argument");
const ident = <T,>(x: T): T => x;
check(ident(5) === 5, "generic arrow function");
const pair = <A, B extends object = {}>(a: A, b: B): [A, B] => [a, b];
check(pair(1, {}).length === 2, "type parameters with constraints and defaults");

// comparisons that look like generics
const lt = count < 2 && count > 0;
check(lt, "a < b && c > d is not a type");
const shifted = (count << 2) >> 1;
check(shifted === 2, "shifts");
const ge = count >= 1;
check(ge, ">= after a value");

// as, satisfies, as const
const anyValue: unknown = "text";
const len = (anyValue as string).length;
check(len === 4, "as cast");
const conf = { mode: "dark" } satisfies Record<string, string>;
check(conf.mode === "dark", "satisfies");
const tuple = [1, 2] as const;
check(tuple[1] === 2, "as const");
const nested = ((anyValue as unknown) as string).toUpperCase();
check(nested === "TEXT", "nested casts");

// type aliases and interfaces, also over several lines
type Id = string | number;
type Handler<E = Error> = (event: E) => void;
type Big = {
    a: number;
    b: { c: string[] };
    f(x: number): string;
};
interface Props extends Shape {
    title: string;
    onClick?: (e: { x: number }) => void;
    readonly items: ReadonlyArray<{ id: Id; label: string }>;
    [key: string]: unknown;
}
const props: Props = { title: "t", items: [], kind: "box" };
check(props.title === "t", "interface with members of every kind");

// type-only exports and imports go; values stay
export type { Id };
export interface Exported {
    x: number;
}
const h: Helper = { help: true };
check(double(2) === 4 && h.help, "import with a type-only specifier");
check(new Point(1, 2).sum() === 3, "an imported class");

// declare
declare const injected: number;
declare function external(x: string): void;
declare global {
    interface Window {
        extra: number;
    }
}

// classes: modifiers, fields, overloads, abstract, implements, index signatures
abstract class Base<T> implements Shape {
    kind = "base";
    protected abstract value(): T;
    public readonly tag: string = "b";
    private secret?: number;
    static made: number = 0;
    declare later: string;
    [extra: string]: unknown;
    constructor() {
        Base.made++;
    }
    describe(): string {
        return this.kind + ":" + String(this.value());
    }
}
class Impl extends Base<number> implements Shape {
    override value(): number {
        return 42;
    }
    over(x: string): string;
    over(x: number): number;
    over(x: any): any {
        return x;
    }
    get double(): number {
        return this.value() * 2;
    }
    set double(v: number) {}
    #priv: number = 1;
    priv(): number {
        return this.#priv;
    }
}
const impl = new Impl();
check(impl.describe() === "base:42" && impl.over(3) === 3 && impl.double === 84 && impl.priv() === 1, "classes");
check(Base.made === 1 && !("later" in impl), "static fields and declare fields");

// function overloads
function pick(x: string): string;
function pick(x: number): number;
function pick(x: string | number): string | number {
    return x;
}
check(pick(1) === 1, "function overloads");

// enums become objects
enum Color {
    Red,
    Green = 5,
    Blue,
}
check(Color.Red === 0 && Color.Green === 5 && Color.Blue === 6 && Color[5] === "Green", "a numeric enum with a reverse map");
const enum Dir {
    Up = "UP",
    Down = "DOWN",
}
check(Dir.Down === "DOWN", "a const enum of strings");
enum Flags {
    A = 1 << 0,
    B = 1 << 1,
    AB = A | B,
}
check(Flags.AB === 3, "enum members that use earlier members");

// object literals: a ':' is not a type there; methods are typed
const obj = {
    a: 1,
    b: count > 0 ? "yes" : "no",
    m(x: number): number {
        return x + 1;
    },
    get g(): number {
        return 2;
    },
    async am(): Promise<void> {},
};
check(obj.m(1) === 2 && obj.b === "yes" && obj.g === 2, "object literals");

// ternaries with parentheses that are no arrow functions
const t1 = count ? (count) : 0;
const t2 = count ? (x: number): number => x : null;
check(t1 === 1 && typeof t2 === "function", "a ternary and an arrow with a return type");

// destructuring with types and defaults
function area({ w, h = 2 }: { w: number; h?: number }): number {
    return w * h;
}
check(area({ w: 3 }) === 6, "a typed parameter pattern");
const { a: renamed, ...others }: { a: number; b: number } = { a: 1, b: 2 };
check(renamed === 1 && others.b === 2, "a typed variable pattern");

// this parameter, type predicates, assertion functions
function bound(this: { n: number }, k: number): number {
    return this.n * k;
}
check(bound.call({ n: 2 }, 3) === 6, "a this parameter");
function isStr(x: unknown): x is string {
    return typeof x === "string";
}
check(isStr("a"), "a type predicate");

// templates, regular expressions and strings with type-like text
const s1 = `a ${count as number} b ${`${names[0]!}`}`;
check(s1 === "a 1 b a", "templates with casts inside");
const re = /a<b>(c):d/g;
check(re.test("a<b>c:d") === true && "x: number".length === 9, "a regular expression and a string");
const div = 6 / 2 / 1;
check(div === 3, "division is not a regular expression");

// async, generators, catch
async function later(ms: number): Promise<number> {
    return ms;
}
function* gen(): Generator<number, void, unknown> {
    yield 1;
}
check([...gen()].length === 1, "a generator");
try {
    throw new Error("x");
} catch (e: unknown) {
    check(e instanceof Error, "a typed catch clause");
}

// a for loop with a typed variable
let total = 0;
for (const n of [1, 2] as number[]) total += n;
for (let i: number = 0; i < 2; i++) total += i;
check(total === 4, "for loops");

// unions in parameters, function types, keyof, typeof, conditional types
type Keys = keyof typeof obj;
type Cond<T> = T extends string ? "s" : T extends number ? "n" : never;
type Tpl = `on${Capitalize<string>}`;
function f2(cb: (a: number, b?: string) => void, k: Keys): void {
    cb(1);
}
let called = false;
f2(() => {
    called = true;
}, "a");
check(called, "function types in parameters");

// the line of an error is the line in this file: the test compares it
// with the line where the Error below is made
export function lineOfThrow(): number {
    const e = new Error("here");
    const m = /strip-corpus\.ts:(\d+)/.exec(String(e.stack));
    return m ? Number(m[1]) : -1;
}

export const corpusDone: boolean = true;

// A module the strip corpus imports: a type, an interface, a function and a class.

export type Helper = { help: boolean };

export interface Shape {
    kind: string;
}

export function double(x: number): number {
    return x * 2;
}

export class Point {
    constructor(
        public_x: number,
        public_y: number,
    ) {
        this.x = public_x;
        this.y = public_y;
    }
    x: number;
    y: number;
    sum(): number {
        return this.x + this.y;
    }
}

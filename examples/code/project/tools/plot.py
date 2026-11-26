"""Plot the height of a particle over time (prints a text chart)."""

import math


class Particle:
    def __init__(self, y=0.0, vy=0.0):
        self.y = y
        self.vy = vy

    def step(self, dt, gravity=9.81):
        self.vy += gravity * dt
        self.y += self.vy * dt
        if self.y > 100.0:
            self.y, self.vy = 100.0, -self.vy * 0.8


def chart(values, width=40):
    top = max(values) or 1.0
    for v in values:
        print("#" * int(v / top * width), f"{v:.1f}")


if __name__ == "__main__":
    p = Particle()
    heights = []
    for frame in range(60):
        p.step(1 / 30)
        heights.append(p.y)
    chart(heights[::4])
    print(f"max: {max(heights):.2f}, pi: {math.pi:.3f}")

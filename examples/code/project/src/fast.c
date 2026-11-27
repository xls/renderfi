/* The inner loop in C, for speed. */
#include <stddef.h>
#include "particles.h"

#define FLOOR 100.0f

void step_all(Particle *p, size_t n, float gravity, float dt) {
    for (size_t i = 0; i < n; i++) {
        p[i].vy += gravity * dt;
        p[i].y += p[i].vy * dt;
        if (p[i].y > FLOOR) {
            p[i].y = FLOOR;
            p[i].vy = -p[i].vy * 0.8f; // bounce
        }
    }
}

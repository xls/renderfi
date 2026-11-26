# Particles

A tiny simulation to try the **code editor** with. Open a file on the left.

- `src/main.rs`: the simulation (Rust)
- `shaders/`: a GLSL and an HLSL shader
- `tools/plot.py` and `tools/stats.ts`: scripts

```rust
let mut world = World::new(9.81);
world.step(1.0 / 60.0);
```

Try *Ctrl+D*, *Alt+drag*, `Ctrl+/` and the [find bar](#find).

// Statistics over a recorded simulation.

interface Sample {
  frame: number;
  y: number;
}

export function mean(samples: Sample[]): number {
  if (samples.length === 0) return 0;
  return samples.reduce((sum, s) => sum + s.y, 0) / samples.length;
}

export class Recorder {
  private samples: Sample[] = [];

  add(frame: number, y: number): void {
    this.samples.push({ frame, y });
  }

  report(): string {
    const m = mean(this.samples);
    return `${this.samples.length} samples, mean height ${m.toFixed(2)}`;
  }
}

const r = new Recorder();
for (let i = 0; i < 10; i++) r.add(i, Math.sin(i / 3) * 50 + 50);
console.log(r.report());

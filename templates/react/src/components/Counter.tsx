import { useState } from "react";

type CounterProps = {
  step: number;
};

export function Counter({ step }: CounterProps) {
  const [count, setCount] = useState(0);

  return (
    <div className="counter">
      <button type="button" onClick={() => setCount((value) => value - step)}>
        -{step}
      </button>
      <output aria-live="polite">{count}</output>
      <button type="button" onClick={() => setCount((value) => value + step)}>
        +{step}
      </button>
    </div>
  );
}

type StatusProps = {
  label: string;
  value: string;
};

export function Status({ label, value }: StatusProps) {
  return (
    <p className="status">
      <span className="status-label">{label}</span>
      <code>{value}</code>
    </p>
  );
}

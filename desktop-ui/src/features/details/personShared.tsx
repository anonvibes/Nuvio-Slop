export function PersonFact({ label, value }: { label: string; value: string }) {
  return <div className="person-fact"><h2>{label}</h2><p>{value}</p></div>;
}

export function initials(name: string) {
  return name.trim().split(/\s+/).slice(0, 2).map((part) => part[0] ?? '').join('').toUpperCase();
}

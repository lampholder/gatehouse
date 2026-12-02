export function NotYetPage({ title, body }: { title: string; body: string }) {
  return (
    <>
      <header className="gh-page-header">
        <h1 className="gh-h1">{title}</h1>
      </header>
      <p className="gh-secondary">{body}</p>
    </>
  );
}

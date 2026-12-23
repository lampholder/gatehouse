// "Name this profile": the + in the sidebar asks for a name first, and
// nothing is created until you confirm.
import { useState, type FormEvent } from "react";
import { Button } from "@vector-im/compound-web";

import { createProfile, type Profile } from "./api";
import { Dialog } from "./Dialog";

export function NewProfileDialog({
  onClose,
  onCreated,
}: {
  onClose: () => void;
  onCreated: (p: Profile) => void;
}) {
  const [name, setName] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const create = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      onCreated(await createProfile(name));
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Dialog title="Name this profile" onClose={onClose}>
      <form className="gh-form" onSubmit={create}>
        <input
          className="gh-jira-input"
          aria-label="Profile name"
          placeholder="For example, Product research"
          value={name}
          maxLength={80}
          autoFocus
          onChange={(e) => setName(e.target.value)}
        />
        <p className="gh-secondary gh-small">
          Name it for the work it's for. Next you choose what Claude can reach; you can rename it later.
        </p>
        {error && <p className="gh-note gh-note--critical gh-small">{error}</p>}
        <div className="gh-actions">
          <Button kind="secondary" size="md" type="button" onClick={onClose}>
            Cancel
          </Button>
          <Button kind="primary" size="md" type="submit" disabled={busy || !name.trim()}>
            Create
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

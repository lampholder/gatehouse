// Jira sign-in (Jira handoff 3). The row on Connection is in ServicesList.
import { jiraSignIn } from "./api";

/** Starts sign-in; errors come back through status, so this never throws. */
export const startJiraSignIn = () => void jiraSignIn().catch(() => {});

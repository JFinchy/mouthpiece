// OpenCode plugin: inject `beans prime` once per session, bound to worktree cwd.
const primedSessions = new Set<string>();

export const BeansPrimePlugin = async ({ $, directory, worktree }: any) => ({
  "experimental.chat.system.transform": async (input: any, output: { system: string[] }) => {
    const sessionKey = String(input?.sessionID || "default");
    if (primedSessions.has(sessionKey)) return;
    primedSessions.add(sessionKey);
    try {
      const targetDir = worktree || directory;
      const proc = targetDir ? $`beans prime`.cwd(targetDir) : $`beans prime`;
      const prime = await proc.text();
      if (prime?.trim()) output.system.push(prime.trim());
    } catch {
      // Ignore when .beans/ is absent or beans CLI is unavailable.
    }
  },
});

import { execFile } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

export async function git(cwd: string, args: string[], opts: { allowFail?: boolean } = {}) {
  return new Promise<{ code: number; stdout: string; stderr: string }>((resolve, reject) => {
    execFile('git', args, { cwd, maxBuffer: 64 * 1024 * 1024 }, (err, stdout, stderr) => {
      const errCode = (err as { code?: unknown } | null)?.code;
      const code = err ? (typeof errCode === 'number' ? errCode : 1) : 0;
      if (err && !opts.allowFail) {
        reject(new Error(`git ${args.join(' ')} failed in ${cwd}:\n${stderr || err.message}`));
        return;
      }
      resolve({ code, stdout, stderr });
    });
  });
}

const out = async (cwd: string, args: string[]) => (await git(cwd, args)).stdout.trim();

export async function isRepo(dir: string) {
  return (await git(dir, ['rev-parse', '--is-inside-work-tree'], { allowFail: true })).stdout.trim() === 'true';
}

export async function repoRoot(dir: string) {
  return out(dir, ['rev-parse', '--show-toplevel']);
}

export async function hasCommits(dir: string) {
  return (await git(dir, ['rev-parse', '--verify', 'HEAD'], { allowFail: true })).code === 0;
}

/** git init + initial commit so worktrees have something to branch from. */
export async function initRepo(dir: string) {
  if (!(await isRepo(dir))) await git(dir, ['init', '-q']);
  if (!(await hasCommits(dir))) {
    await git(dir, ['add', '-A']);
    await git(dir, ['-c', 'user.name=Agent Crew', '-c', 'user.email=agent-crew@localhost',
      'commit', '-q', '--allow-empty', '-m', 'Initial commit']);
  }
}

export const currentBranch = (dir: string) => out(dir, ['rev-parse', '--abbrev-ref', 'HEAD']);
export const headCommit = (dir: string) => out(dir, ['rev-parse', 'HEAD']);

/** Dirty means tracked/untracked changes, ignoring the orchestrator's own folder. */
export async function isDirty(dir: string) {
  const s = await out(dir, ['status', '--porcelain', '--', '.', ':(exclude).orchestrator']);
  return s.length > 0;
}

/** Keep run data out of git without touching the user's tracked .gitignore. */
export async function excludeFromGit(repo: string, pattern: string) {
  const gitDir = path.resolve(repo, await out(repo, ['rev-parse', '--git-common-dir']));
  const file = path.join(gitDir, 'info', 'exclude');
  fs.mkdirSync(path.dirname(file), { recursive: true });
  const existing = fs.existsSync(file) ? fs.readFileSync(file, 'utf8') : '';
  if (!existing.split('\n').includes(pattern)) fs.appendFileSync(file, `${existing.endsWith('\n') || !existing ? '' : '\n'}${pattern}\n`);
}

export async function branchExists(repo: string, branch: string) {
  return (await git(repo, ['rev-parse', '--verify', '--quiet', `refs/heads/${branch}`], { allowFail: true })).code === 0;
}

export async function addWorktree(repo: string, dir: string, branch: string, from: string) {
  await git(repo, ['worktree', 'prune']);
  fs.mkdirSync(path.dirname(dir), { recursive: true });
  if (await branchExists(repo, branch)) {
    await git(repo, ['worktree', 'add', '-f', dir, branch]);
  } else {
    await git(repo, ['worktree', 'add', '-f', '-b', branch, dir, from]);
  }
}

export async function removeWorktree(repo: string, dir: string) {
  await git(repo, ['worktree', 'remove', '--force', dir], { allowFail: true });
  fs.rmSync(dir, { recursive: true, force: true });
  await git(repo, ['worktree', 'prune'], { allowFail: true });
}

export async function deleteBranch(repo: string, branch: string) {
  await git(repo, ['branch', '-D', branch], { allowFail: true });
}

const AUTHOR = ['-c', 'user.name=Agent Crew', '-c', 'user.email=agent-crew@localhost'];

/** Commit everything in the worktree. Returns false when there was nothing to commit. */
export async function commitAll(cwd: string, message: string) {
  await git(cwd, ['add', '-A']);
  const staged = (await git(cwd, ['diff', '--cached', '--quiet'], { allowFail: true })).code !== 0;
  const merging = fs.existsSync(path.join(await gitDir(cwd), 'MERGE_HEAD'));
  if (!staged && !merging) return false;
  await git(cwd, [...AUTHOR, 'commit', '-q', '--no-verify', '-m', message]);
  return true;
}

async function gitDir(cwd: string) {
  return path.resolve(cwd, await out(cwd, ['rev-parse', '--git-dir']));
}

export async function unmergedFiles(cwd: string) {
  const s = await out(cwd, ['diff', '--name-only', '--diff-filter=U']);
  return s ? s.split('\n') : [];
}

/** Merge `branch` into the worktree at `cwd`. On conflict the merge is left in progress. */
export async function merge(cwd: string, branch: string, message: string) {
  const r = await git(cwd, [...AUTHOR, 'merge', '--no-ff', '--no-verify', '-m', message, branch], { allowFail: true });
  if (r.code === 0) return { ok: true as const, conflicts: [] as string[] };
  const conflicts = await unmergedFiles(cwd);
  if (!conflicts.length) throw new Error(`merge of ${branch} failed: ${r.stderr || r.stdout}`);
  return { ok: false as const, conflicts };
}

export async function abortMerge(cwd: string) {
  await git(cwd, ['merge', '--abort'], { allowFail: true });
}

export async function diff(repo: string, base: string, branch: string) {
  const [stat, patch] = await Promise.all([
    out(repo, ['diff', '--stat', `${base}...${branch}`]),
    git(repo, ['diff', `${base}...${branch}`]).then((r) => r.stdout),
  ]);
  return { stat, patch };
}

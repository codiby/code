import { z } from 'zod';
import type { RouteDocs } from '../openapi';

// ── Shared schemas ──────────────────────────────────────────────────────────

const ok = z.object({ ok: z.literal(true) });

const pathQuery = z.object({ path: z.string().describe('Absolute path.') });

const fileEntry = z.object({
  name: z.string(),
  path: z.string().describe('Absolute path.'),
  type: z.enum(['file', 'dir']),
});

const resource = z.object({
  id: z.string().describe('Resource id (UUID).'),
  sessionId: z.string(),
  name: z.string().describe('Display name.'),
  kind: z.string().describe('image, mockup, snippet, file, other (freeform).'),
  mime: z.string(),
  ext: z.string().describe('Extension without the dot; may be empty.'),
  size: z.number().describe('Bytes.'),
  createdAt: z.number().describe('Epoch ms.'),
  updatedAt: z.number().describe('Epoch ms.'),
  path: z.string().describe('Absolute path of the blob on disk.'),
  url: z.string().describe('Bridge-relative URL serving the raw bytes.'),
});

const prLink = z.object({
  prNumber: z.number().int(),
  title: z.string(),
  url: z.string(),
  headRefName: z.string(),
  state: z.string().describe('OPEN, CLOSED, MERGED…'),
  repo: z.string().optional().describe('"owner/name".'),
  cwd: z.string().optional(),
  linkedAt: z.number().optional().describe('Epoch ms.'),
  linkedBy: z.enum(['user', 'agent']).optional(),
});

const prLinks = z.object({ ok: z.literal(true), links: z.array(prLink) });

/** PR numbers arrive as numbers from the UI and as strings from some callers;
 *  the handler runs `Number(String(x))` on them. */
const prQuery = z.object({
  cwd: z.string().optional().describe('Repository folder (default: the bridge cwd).'),
});

/** Docs with zod schemas for this domain's routes; they override api/route-docs.ts. */
export const filesDocs: RouteDocs = {
  // ── Session resources ────────────────────────────────────────────────────
  'GET /sessions/:id/resources': {
    tags: ['Resources'],
    summary: 'Files and images attached to a session',
    description: 'Newest first.',
    query: z.object({ kind: z.string().optional().describe('Only resources of this kind.') }),
    response: z.array(resource),
  },
  'POST /sessions/:id/resources': {
    tags: ['Resources'],
    summary: 'Attach a resource (JSON or multipart file upload)',
    description:
      'Accepts `multipart/form-data` (fields `file` (required), `name`, `kind`, `mime`) or JSON. ' +
      'In JSON, one of `data` (base64 bytes) or `content` (text) is required. Answers 201 with the resource. ' +
      'The body schema below covers the JSON form only.',
    body: z.object({
      name: z.string().optional().describe('Display name (default: `<kind>-<timestamp>`).'),
      kind: z.string().optional().describe('image, mockup, snippet, file (default), other.'),
      mime: z.string().optional().describe('Default: inferred from the name\'s extension.'),
      data: z.string().optional().describe('Base64-encoded bytes (photos, screenshots).'),
      content: z.string().optional().describe('Raw text (mockups, snippets).'),
    }),
    response: resource,
  },
  'GET /sessions/:id/resources/:rid': {
    tags: ['Resources'],
    summary: 'One resource\'s metadata',
    response: resource,
  },
  'GET /sessions/:id/resources/:rid/raw': {
    tags: ['Resources'],
    summary: 'One resource\'s content',
    description: 'The raw bytes, served with the resource\'s mime type.',
  },
  'POST /sessions/:id/resources/:rid/update': {
    tags: ['Resources'],
    summary: 'Rename or update a resource',
    description: 'Metadata only; the blob is not touched. Empty strings are ignored.',
    body: z.object({
      name: z.string().optional(),
      kind: z.string().optional(),
    }),
    response: resource,
  },
  'POST /sessions/:id/resources/:rid/delete': {
    tags: ['Resources'],
    summary: 'Delete a resource',
    response: ok,
  },

  // ── Files ────────────────────────────────────────────────────────────────
  'GET /files/complete': {
    tags: ['Files'],
    summary: 'List directories under a prefix',
    description:
      'Directory autocomplete. A prefix ending in a separator lists that folder\'s subfolders; otherwise the parent\'s ' +
      'subfolders whose name starts with the last segment. Each result ends with a separator.',
    query: z.object({ prefix: z.string().optional().describe('Path prefix (default "/").') }),
    response: z.array(z.string()),
  },
  'GET /folders': {
    tags: ['Files'],
    summary: 'Folder picker: subfolders of a path, with git branches',
    description: '`~` and `~/…` expand to the home folder. A folder that cannot be read answers 200 with `dirs: []` and `error`.',
    query: z.object({ path: z.string().optional().describe('Folder to list (default: home).') }),
    response: z.object({
      path: z.string().describe('Resolved folder.'),
      parent: z.string().nullable().describe('Parent folder; null at the filesystem root.'),
      home: z.string(),
      dirs: z.array(z.object({
        name: z.string(),
        path: z.string(),
        git_branch: z.string().nullable().describe('Checked-out branch (or short sha) when the folder is a git checkout.'),
      })),
      error: z.string().optional(),
    }),
  },
  'GET /folders/home': {
    tags: ['Files'],
    summary: 'Current user\'s home directory',
    response: z.object({ home: z.string() }),
  },
  'GET /files': {
    tags: ['Files'],
    summary: 'List files in a directory',
    description: 'Folders first. Dependency/build folders and OS junk files are skipped. A missing folder gives `[]`.',
    query: z.object({ path: z.string().optional().describe('Folder (default "/").') }),
    response: z.array(fileEntry),
  },
  'GET /files/index': {
    tags: ['Files'],
    summary: 'Build a flat file index for a repo root (for fuzzy file picker)',
    description: 'Up to 10,000 entries, 10 levels deep, cached for 30 s per root.',
    query: z.object({ root: z.string().describe('Folder to index.') }),
    response: z.array(fileEntry.extend({ rel: z.string().describe('Path relative to `root`.') })),
  },
  'GET /files/content': {
    tags: ['Files'],
    summary: 'Read a file',
    description: 'UTF-8 text. Files over 10 MB answer 413 with `tooLarge: true`.',
    query: pathQuery,
    response: z.object({ path: z.string(), content: z.string() }),
  },
  'GET /files/raw': {
    tags: ['Files'],
    summary: 'A file\'s raw bytes',
    description: 'Content-type guessed from the extension (images), otherwise application/octet-stream. Files over 50 MB answer 413.',
    query: pathQuery,
  },
  'POST /files/write': {
    tags: ['Files'],
    summary: 'Write a file',
    body: z.object({
      path: z.string().describe('Absolute path.'),
      content: z.string().describe('UTF-8 text; replaces the whole file.'),
    }),
    response: ok,
  },
  'POST /files/write-raw': {
    tags: ['Files'],
    summary: 'Overwrite a file with the raw request body',
    description: 'The request body is the file\'s raw bytes (any content-type), not JSON.',
    query: pathQuery,
    response: z.object({ ok: z.literal(true), path: z.string() }),
  },
  'POST /files/delete': {
    tags: ['Files'],
    summary: 'Delete a file or directory',
    description: 'Directories are removed recursively.',
    query: pathQuery,
    response: ok,
  },
  'POST /sessions/:id/snippets': {
    tags: ['Files'],
    summary: 'Save pasted text as a file in the session',
    description: 'Written to `~/.codiby/<sessionId>/<uuid>[.<ext>]`.',
    body: z.object({
      content: z.string(),
      ext: z.string().optional().describe('File extension; sanitized to 12 alphanumerics.'),
    }),
    response: z.object({
      path: z.string().describe('Absolute path of the saved file.'),
      name: z.string().describe('File name.'),
      uuid: z.string(),
    }),
  },
  'POST /files/rename': {
    tags: ['Files'],
    summary: 'Rename / move a path',
    description: '404 when `from` is missing, 409 when `to` exists.',
    body: z.object({
      from: z.string().describe('Absolute source path.'),
      to: z.string().describe('Absolute target path.'),
    }),
    response: ok,
  },
  'POST /files': {
    tags: ['Files'],
    summary: 'Create a file or directory',
    description: 'Creates an empty file, or one directory (parents must exist). 409 when the path exists.',
    body: z.object({
      path: z.string().describe('Absolute path.'),
      kind: z.enum(['file', 'dir']).optional().describe('Default "file"; any other value is a 400.'),
    }),
    response: ok,
  },
  'POST /files/reveal': {
    tags: ['Files'],
    summary: 'Reveal a path in the OS file manager (Finder)',
    description: 'Finder on macOS, Explorer on Windows; on Linux opens the parent folder.',
    body: z.object({ path: z.string().describe('Absolute path.') }),
    response: ok,
  },

  // ── Git ──────────────────────────────────────────────────────────────────
  'GET /files/original': {
    tags: ['Files'],
    summary: 'Git blob of a file at HEAD (or merge-base of `base`)',
    description: 'Used to compute diffs. Returns empty content when the file is untracked or git fails.',
    query: z.object({
      path: z.string().describe('Absolute path of the file.'),
      base: z.string().optional().describe('Branch to diff against (merge-base vs HEAD).'),
    }),
    response: z.object({ path: z.string(), content: z.string() }),
  },
  'GET /git/changes': {
    tags: ['Git'],
    summary: 'List modified files for a repo root',
    description:
      'Without `base`: staged files, then unstaged and untracked ones (a file staged and modified appears twice). ' +
      'With `base`: every path that differs from the branch\'s fork point, all with `staged: false`. ' +
      'Paths outside `root` are dropped. Not a git repo gives `[]`.',
    query: z.object({
      root: z.string().describe('Folder inside the repo.'),
      base: z.string().optional().describe('Compare against this branch\'s merge-base instead of the index.'),
    }),
    response: z.array(z.object({
      path: z.string().describe('Absolute path.'),
      staged: z.boolean(),
      untracked: z.boolean().optional(),
      additions: z.number().optional(),
      deletions: z.number().optional(),
    })),
  },
  'POST /git/stage': {
    tags: ['Git'],
    summary: 'Stage files (`git add`)',
    description: 'Paths outside the repo are dropped. `unstage: true` is kept for the old `/git-stage` path; use `/git/unstage`.',
    body: z.object({
      root: z.string().describe('Folder inside the repo.'),
      files: z.array(z.string()).min(1).describe('Paths, absolute or relative to the repo top level.'),
      unstage: z.boolean().optional().describe('Deprecated: `git reset HEAD` instead of `git add`.'),
    }),
    response: ok,
  },
  'POST /git/unstage': {
    tags: ['Git'],
    summary: 'Unstage files (`git reset HEAD`)',
    description: 'Paths outside the repo are dropped.',
    body: z.object({
      root: z.string().describe('Folder inside the repo.'),
      files: z.array(z.string()).min(1).describe('Paths, absolute or relative to the repo top level.'),
    }),
    response: ok,
  },
  'POST /git/discard': {
    tags: ['Git'],
    summary: 'Discard working-tree changes (restore tracked files, delete untracked ones)',
    description: 'Paths outside the repo are skipped. Destructive for untracked files.',
    body: z.object({
      root: z.string().describe('Folder inside the repo.'),
      files: z.array(z.string()).min(1).describe('Paths, absolute or relative to `root`.'),
    }),
    response: z.object({
      ok: z.literal(true),
      restored: z.number().describe('Tracked files restored from the index.'),
      removed: z.number().describe('Untracked files deleted.'),
    }),
  },
  'GET /git/info': {
    tags: ['Git'],
    summary: 'Git info for a directory (branch, worktrees, parent branch, package manager)',
    description: 'A path that is not a git checkout answers 200 with `is_git: false`.',
    query: pathQuery,
    response: z.object({
      is_git: z.boolean(),
      branch: z.string().optional(),
      top_level: z.string().optional(),
      worktrees: z.array(z.object({ path: z.string(), branch: z.string() })).optional(),
      parent_branch: z.string().nullable().optional().describe('Branch this one was cut from (reflog).'),
      package_manager: z.string().nullable().optional().describe('bun, yarn, pnpm or npm.'),
      has_env: z.boolean().optional().describe('A .env exists in the folder or repo top level.'),
      error: z.string().optional(),
    }),
  },
  'GET /git/branches': {
    tags: ['Git'],
    summary: 'List branches for a repo',
    description: 'On failure answers 200 with empty lists and `error`.',
    query: z.object({ cwd: z.string().describe('Folder inside the repo.') }),
    response: z.object({
      current: z.string(),
      local: z.array(z.string()),
      remote: z.array(z.string()).describe('origin branches without a local counterpart, `origin/` stripped.'),
      error: z.string().optional(),
    }),
  },
  'POST /git/checkout': {
    tags: ['Git'],
    summary: 'Checkout a branch',
    description:
      'When local changes block the switch, answers 409 with `dirty`; call again with `resolve` to stash or commit them. ' +
      'A branch checked out in another worktree answers 409 with `alreadyInWorktree`.',
    body: z.object({
      cwd: z.string().describe('Folder inside the repo.'),
      branch: z.string(),
      resolve: z.object({
        mode: z.enum(['stash', 'commit']),
        message: z.string(),
        includeUntracked: z.boolean().optional(),
      }).optional().describe('Move blocking local changes out of the way first.'),
      restoreStash: z.string().optional().describe('Sha of a stash made by an earlier `resolve: stash`; popped after switching.'),
    }),
    response: z.object({
      ok: z.literal(true),
      branch: z.string(),
      previous: z.string(),
      stash: z.object({ sha: z.string(), message: z.string() }).optional(),
      warning: z.string().optional(),
    }),
  },
  'GET /prs': {
    tags: ['Git'],
    summary: 'List GitHub PRs (via `gh`) for a repo',
    description: 'The 20 most recent PRs in any state. `gh` failures give `[]`.',
    query: z.object({
      cwd: z.string().describe('Repository folder.'),
      session: z.string().optional().describe('Session name; keeps only PRs whose title or branch shares a word (>2 chars) with it.'),
    }),
    response: z.array(z.object({
      number: z.number(),
      title: z.string(),
      headRefName: z.string(),
      state: z.string(),
      url: z.string(),
      isDraft: z.boolean(),
    })),
  },
  'GET /prs/:number': {
    tags: ['Git'],
    summary: 'PR detail via `gh pr view`',
    description: '`gh pr view --json` output, plus `repo` (the repo\'s merge policy) when it could be read.',
    query: prQuery,
    response: z.object({
      number: z.number(),
      title: z.string(),
      state: z.string(),
      url: z.string(),
      repo: z.record(z.string(), z.unknown()).optional().describe('nameWithOwner, allowed merge methods, viewerPermission…'),
    }).catchall(z.unknown()),
  },
  'GET /prs/:number/diff': {
    tags: ['Git'],
    summary: 'A pull request\'s diff',
    query: prQuery,
    response: z.object({ diff: z.string().describe('Unified diff from `gh pr diff`.') }),
  },
  'GET /prs/:number/review-threads': {
    tags: ['Git'],
    summary: 'A pull request\'s review threads',
    query: prQuery,
    response: z.object({
      threads: z.array(z.object({
        id: z.number().describe('Root comment id; reply to it with `replyTo`.'),
        path: z.string(),
        line: z.number().nullable(),
        side: z.string().nullable(),
        diffHunk: z.string(),
        comments: z.array(z.object({
          id: z.number(),
          author: z.string(),
          body: z.string(),
          createdAt: z.string(),
          url: z.string(),
        })),
      })),
    }),
  },
  'POST /prs/:number/comment': {
    tags: ['Git'],
    summary: 'Comment on a pull request',
    description: 'With `replyTo`, replies inside that review thread instead.',
    body: z.object({
      cwd: z.string().describe('Repository folder.'),
      body: z.string().describe('Comment text (must not be blank).'),
      replyTo: z.union([z.number().int(), z.string()]).nullable().optional().describe('Review-thread root comment id.'),
    }),
    response: ok,
  },
  'POST /prs/:number/merge': {
    tags: ['Git'],
    summary: 'Merge a pull request',
    description: 'A merged, closed or draft PR, or a no-op `gh` warning, answers 409 with `merged: false`.',
    body: z.object({
      cwd: z.string().describe('Repository folder.'),
      method: z.enum(['merge', 'squash', 'rebase']),
      deleteBranch: z.boolean().optional(),
      auto: z.boolean().optional().describe('Enable auto-merge instead of merging now.'),
      subject: z.string().optional().describe('Merge commit subject.'),
      bodyText: z.string().optional().describe('Merge commit body.'),
    }),
    response: z.object({
      ok: z.literal(true),
      merged: z.literal(true),
      auto: z.boolean(),
      output: z.string().describe('`gh pr merge` stdout.'),
    }),
  },

  // ── PR links ─────────────────────────────────────────────────────────────
  'GET /pr-links': {
    tags: ['PR Links'],
    summary: 'All persisted PR links, keyed by session id (each value is a list)',
    response: z.record(z.string(), z.array(prLink)),
  },
  'GET /sessions/:id/pr-links': {
    tags: ['PR Links'],
    summary: 'List the PRs linked to a session',
    response: z.object({ links: z.array(prLink) }),
  },
  'POST /sessions/:id/pr-links/update': {
    tags: ['PR Links'],
    summary: 'Link a PR to a session (upsert), or replace the whole list with { links: [...] }',
    description: 'A bare link replaces the entry for the same PR (number + repo) or is appended.',
    body: z.union([z.object({ links: z.array(prLink) }), prLink]),
    response: prLinks,
  },
  'POST /sessions/:id/pr-links/remove': {
    tags: ['PR Links'],
    summary: 'Unlink one PR from a session, or all of them when prNumber is omitted',
    query: z.object({
      prNumber: z.coerce.number().int().optional().describe('Unlink just this PR; omit to unlink every PR on the session.'),
      repo: z.string().optional().describe('"owner/name" — disambiguates when a session spans two repositories.'),
    }),
    response: prLinks,
  },

  // ── Search ───────────────────────────────────────────────────────────────
  'GET /files/search': {
    tags: ['Search'],
    summary: 'ripgrep content search',
    description: 'Up to 100 matches (5 per file). A missing `root` or `q` gives `{ results: [] }`. Falls back to grep without ripgrep.',
    query: z.object({
      root: z.string().optional().describe('Folder to search.'),
      q: z.string().optional().describe('Regex pattern.'),
      case: z.enum(['smart', 'sensitive', 'insensitive']).optional().describe('Default smart; unknown values mean smart.'),
      ignore: z.string().optional().describe('Comma-separated ignore globs (max 32).'),
    }),
    response: z.object({
      results: z.array(z.object({
        file: z.string().describe('Path relative to `root`.'),
        line: z.number(),
        text: z.string().describe('Matched line, trimmed to 200 chars.'),
      })),
    }),
  },

  // ── Worktree ─────────────────────────────────────────────────────────────
  'POST /git/worktrees': {
    tags: ['Worktree'],
    summary: 'Create a git worktree',
    description:
      'Answers `text/event-stream`: `log` events with setup output, then `done` (data: JSON `{ path, branch }`) or `error`. ' +
      'The worktree lands in `<repo>/.worktrees/<branch>`.',
    body: z.object({
      repo_path: z.string().describe('Repository folder.'),
      branch: z.string().describe('Branch name; characters outside [A-Za-z0-9_-/.] become "-".'),
      new_branch: z.boolean().optional().describe('Create a fresh branch (default true); false attaches an existing one.'),
      source_branch: z.string().optional().describe('Start point for a new branch (default HEAD).'),
      pull_source: z.boolean().optional().describe('Fetch `source_branch` from origin first and branch from origin/<source>.'),
      copy_env: z.boolean().optional().describe('Copy .env from the repo.'),
      install_deps: z.boolean().optional(),
      copy_node_modules: z.boolean().optional(),
      link_node_modules: z.boolean().optional().describe('Symlink the repo\'s node_modules.'),
      package_manager: z.string().optional().describe('bun, yarn, pnpm or npm (default).'),
    }),
  },
  'POST /git/worktrees/remove': {
    tags: ['Worktree'],
    summary: 'Remove a git worktree',
    description: 'Forced (uncommitted changes are lost). Refuses the main worktree.',
    body: z.object({
      repo_path: z.string().describe('Repository folder.'),
      worktree_path: z.string().describe('Worktree folder to remove.'),
    }),
    response: z.object({ ok: z.literal(true), removed: z.boolean() }),
  },

  // ── LSP ──────────────────────────────────────────────────────────────────
  'GET /lsp/languages': {
    tags: ['LSP'],
    summary: 'Supported language servers',
    response: z.array(z.string()).describe('Language ids.'),
  },
  'GET /lsp/ws/:sessionId/:languageId': {
    tags: ['WebSockets'],
    summary: 'Language Server Protocol WebSocket (upgrade)',
    description: 'Bidirectional LSP JSON-RPC bridged to a language server. WebSocket upgrade only.',
    responses: { '101': { description: 'Switching Protocols (WebSocket)' } },
  },
};

import { fetchArchived, fetchHome } from '../src/api/home';
import { fetchSession } from '../src/api/sessions';

const row = (id: string, status: string) => ({
  id,
  name: id,
  cwd: '/tmp',
  updated_at: 1,
  status,
});
const everything = [row('now', 'open'), row('old', 'archived')];

/** Un bridge de mentira; `filters` dice si conoce el filtro. */
function serve(filters: boolean) {
  const asked: string[] = [];
  (globalThis as { fetch: unknown }).fetch = jest.fn(async (url: string) => {
    const [path, query = ''] = url.replace(/^https?:\/\/[^/]+/, '').split('?');
    asked.push(query.length > 0 ? `${path}?${query}` : path!);
    const want = filters ? query.split('=')[1] : undefined;
    const sessions = everything.filter(
      item => want === undefined || item.status === want,
    );
    const body =
      path === '/mobile/home'
        ? {
            sessions,
            ...(filters ? { archivedCount: 1 } : {}),
            preferences: { projects: [] },
            hostId: 'host_1',
          }
        : sessions;
    return {
      ok: true,
      status: 200,
      headers: { get: () => null },
      json: async () => body,
      text: async () => JSON.stringify(body),
    };
  });
  return asked;
}

test.each([
  ['un bridge con filtro', true],
  ['un bridge anterior', false],
])('%s: el Home trae solo las activas y la cuenta', async (name, filters) => {
  const base = `http://${filters ? 'new' : 'prev'}`;
  const asked = serve(filters);
  const home = await fetchHome(base, '', 's');
  expect(asked[0]).toBe('/mobile/home?sessions=open');
  expect(home.sessions.map(item => item.id)).toEqual(['now']);
  expect(home.archivedCount).toBe(1);

  const archived = await fetchArchived(base, '', 's');
  expect(archived.map(item => item.id)).toEqual(['old']);
});

test.each([true, false])(
  'un enlace a una archivada la encuentra (filtro: %s)',
  async filters => {
    serve(filters);
    expect((await fetchSession('http://h', '', 's', 'old'))?.id).toBe('old');
    expect((await fetchSession('http://h', '', 's', 'now'))?.id).toBe('now');
    expect(await fetchSession('http://h', '', 's', 'gone')).toBeNull();
  },
);

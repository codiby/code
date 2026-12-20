import { modelName } from '../src/lib/modelName';

test('model ids read like their names', () => {
  expect(
    ['claude-opus-5-5', 'sonnet[1m]', 'claude-sonnet-4-20250514', 'haiku', 'gpt-5.2-codex'].map(
      modelName,
    ),
  ).toEqual(['Opus 5.5', 'Sonnet 1M', 'Sonnet 4', 'Haiku', 'gpt-5.2-codex']);
});

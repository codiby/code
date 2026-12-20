import React from 'react';
import { Keyboard } from 'react-native';
import ReactTestRenderer, { act } from 'react-test-renderer';

import { useKeyboardHeight } from '../src/lib/useKeyboardHeight';

const mockTracked = { value: 0 };
jest.mock('react-native-reanimated', () => {
  const { useRef } = require('react');
  return {
    useAnimatedKeyboard: () => ({ height: mockTracked }),
    // Read when asked, like a shared value on the UI thread.
    useDerivedValue: (read: () => number) => ({
      get value() {
        return read();
      },
    }),
    useSharedValue: (value: number) => useRef({ value }).current,
    withDelay: (_: number, value: number) => value,
    withTiming: (value: number) => value,
  };
});
jest.mock('react-native-safe-area-context', () => ({
  useSafeAreaInsets: () => ({ top: 0, bottom: 24 }),
}));

type Listener = (event: { endCoordinates: { height: number } }) => void;
const listeners: Record<string, Listener> = {};
let height!: { value: number };
function Probe() {
  height = useKeyboardHeight();
  return null;
}

beforeEach(() => {
  mockTracked.value = 0;
  jest.spyOn(Keyboard, 'addListener').mockImplementation(((name: string, fn: Listener) => {
    listeners[name] = fn;
    return { remove: () => delete listeners[name] };
  }) as never);
});

test('the keyboard still counts when Reanimated is stuck on a dead window', async () => {
  let tree!: ReactTestRenderer.ReactTestRenderer;
  await act(async () => {
    tree = ReactTestRenderer.create(<Probe />);
  });
  expect(height.value).toBe(0);
  listeners.keyboardDidShow!({ endCoordinates: { height: 300 } });
  // Both sources measure from the bottom of the screen: 300 plus the bar.
  expect(height.value).toBe(324);
  mockTracked.value = 324;
  expect(height.value).toBe(324);
  mockTracked.value = 0;
  listeners.keyboardDidHide!({ endCoordinates: { height: 0 } });
  expect(height.value).toBe(0);
  await act(async () => tree.unmount());
  expect(Object.keys(listeners)).toEqual([]);
});

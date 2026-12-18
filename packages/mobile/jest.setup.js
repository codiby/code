/* eslint-env jest */
/**
 * Native push modules have no JS fallback; tests get inert stand-ins so any
 * import path that reaches them loads. src/push/native.ts only requires them
 * when their TurboModule is linked, which it never is under Jest — tests that
 * exercise push mock src/push/native directly (see __tests__/push*.test.ts).
 */

jest.mock('@react-native-firebase/app', () => ({
  getApps: jest.fn(() => []),
  getApp: jest.fn(),
}));

jest.mock('@react-native-firebase/messaging', () => ({
  getMessaging: jest.fn(() => ({})),
  getToken: jest.fn(async () => 'test-fcm-token'),
  onMessage: jest.fn(() => () => undefined),
  onTokenRefresh: jest.fn(() => () => undefined),
  onNotificationOpenedApp: jest.fn(() => () => undefined),
  getInitialNotification: jest.fn(async () => null),
  setBackgroundMessageHandler: jest.fn(),
}));

jest.mock('react-native-notify-kit', () => require('./jest/notifyKitMock'));

// The hub's device token and key (src/config/hub.ts): an in-memory keychain.
jest.mock('react-native-keychain', () => {
  const store = new Map();
  return {
    ACCESSIBLE: { AFTER_FIRST_UNLOCK: 'AccessibleAfterFirstUnlock' },
    setGenericPassword: jest.fn(async (username, password, options) => {
      store.set(options?.service ?? 'default', { username, password });
      return { service: options?.service ?? 'default', storage: 'mock' };
    }),
    getGenericPassword: jest.fn(async options => store.get(options?.service ?? 'default') ?? false),
    resetGenericPassword: jest.fn(async options => store.delete(options?.service ?? 'default')),
  };
});

jest.mock('react-native-camera-kit', () => ({
  Camera: () => null,
  CameraType: { Back: 'back', Front: 'front' },
}));

// Direct channels (src/p2p/manager.ts): never connect under Jest.
jest.mock('react-native-webrtc', () => ({
  RTCPeerConnection: jest.fn(),
  RTCSessionDescription: jest.fn(),
  RTCIceCandidate: jest.fn(),
}));

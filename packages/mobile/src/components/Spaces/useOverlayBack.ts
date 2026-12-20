import { useEffect, useRef } from 'react';
import { BackHandler } from 'react-native';

import * as PredictiveBack from '../../lib/predictiveBack';

/** Mientras la capa está abierta, «atrás» la cierra en vez de salir de la app. */
export function useOverlayBack(visible: boolean, onClose: () => void) {
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    if (!visible) {
      return;
    }
    if (PredictiveBack.IS_SUPPORTED) {
      PredictiveBack.acquire({ onCommit: () => close.current() });
      return () => PredictiveBack.release();
    }
    const subscription = BackHandler.addEventListener(
      'hardwareBackPress',
      () => {
        close.current();
        return true;
      },
    );
    return () => subscription.remove();
  }, [visible]);
}

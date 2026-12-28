/** Return and Esc also finish or cancel a word being composed (Japanese,
    Chinese and so on). WebKit reports that press as key 229, after the
    composing has ended. */
export const composing = (e: KeyboardEvent | { nativeEvent: KeyboardEvent }) => {
  const k = "nativeEvent" in e ? e.nativeEvent : e;
  return k.isComposing || k.keyCode === 229;
};

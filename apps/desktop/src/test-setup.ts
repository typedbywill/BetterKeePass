import '@testing-library/jest-dom/vitest';

// jsdom não implementa scrollIntoView.
if (typeof Element !== 'undefined' && !Element.prototype.scrollIntoView) {
  Element.prototype.scrollIntoView = () => {};
}

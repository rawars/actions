import '@testing-library/jest-dom/vitest'
Object.defineProperty(globalThis, 'ResizeObserver', { writable: true, configurable: true, value: class { observe() {} unobserve() {} disconnect() {} } })

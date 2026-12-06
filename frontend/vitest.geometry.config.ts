import { defineConfig } from 'vitest/config'

export default defineConfig({
  test: {
    environment: 'jsdom',
    include: ['verification/**/*.test.tsx'],
    testTimeout: 15000,
  },
})

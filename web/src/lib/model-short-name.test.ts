import { describe, expect, it } from 'vitest'
import { shortModelName } from './model-short-name'

describe('shortModelName', () => {
  it('keeps the family and the size', () => {
    expect(shortModelName('Gemma-4-26B-A4B-it-Q4_K_M')).toBe('Gemma 4 26B')
    expect(shortModelName('gemma-4-12b-uncensored:latest')).toBe('Gemma 4 12B')
    expect(shortModelName('qwen3:0.6b')).toBe('Qwen3 0.6B')
    expect(shortModelName('Qwen3-30B-A3B-Instruct-2507')).toBe('Qwen3 30B')
    expect(shortModelName('llama3.2:1b')).toBe('Llama3.2 1B')
    expect(shortModelName('gemma-3n-E4B-it')).toBe('Gemma 3n E4B')
  })

  it('drops an organization and a file ending', () => {
    expect(shortModelName('meta-llama/Llama-3.1-8B-Instruct')).toBe('Llama 3.1 8B')
    expect(shortModelName('Mistral-7B-Instruct-v0.3.gguf')).toBe('Mistral 7B')
  })

  it('takes at most two words of the family', () => {
    expect(shortModelName('qwen3.6-hauhau-abliterated:35b-a3b')).toBe('Qwen3.6 Hauhau 35B')
  })

  it('keeps a name with no size whole', () => {
    expect(shortModelName('gpt-4o')).toBe('gpt-4o')
    expect(shortModelName('claude-sonnet-4-5')).toBe('claude-sonnet-4-5')
    expect(shortModelName('7b')).toBe('7b')
  })
})

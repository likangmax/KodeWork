import { useCallback, useEffect, useRef, useState } from 'react'
import { isErrorMessage } from '../message'

/** Owns status text, severity and its expiry timer. */
export function useStatusMessage() {
  const [message, setMessageState] = useState('')
  const [messageIsError, setMessageIsError] = useState(false)
  const messageTimer = useRef<number | null>(null)
  // Enhanced message: errors are highlighted and any message expires so a
  // later poll/success cannot permanently overwrite an important error.
  const setMessage = useCallback((text: string) => {
    const isError = isErrorMessage(text)
    setMessageState(text)
    setMessageIsError(isError)
    if (messageTimer.current !== null) window.clearTimeout(messageTimer.current)
    messageTimer.current = window.setTimeout(() => {
      setMessageState((current) => (current === text ? '' : current))
      setMessageIsError(false)
    }, isError ? 30000 : 10000)
  }, [])

  useEffect(() => () => {
    if (messageTimer.current !== null) window.clearTimeout(messageTimer.current)
  }, [])
  return { message, messageIsError, setMessage }
}

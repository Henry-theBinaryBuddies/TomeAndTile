// The package ships no types. `library.ts` describes the few members it uses itself.
declare module '@3d-dice/dice-box-threejs' {
	const DiceBox: new (selector: string, config?: Record<string, unknown>) => object;
	export default DiceBox;
}

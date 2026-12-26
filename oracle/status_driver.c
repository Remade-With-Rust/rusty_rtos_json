/* The C arm of the STATUS differential: JSON_Validate's whole answer, for
 * every corpus file and for every prefix of it.
 *
 * `core_json.c` is compiled VERBATIM out of the pinned checkout; nothing here
 * copies or edits it. `probe.c` folds the refusals into one, because its
 * question is "did the C accept it". This one keeps them apart: a caller that
 * reads a stream waits for more bytes on JSONPartial and drops the document on
 * JSONIllegalDocument, so a port that swapped the two would pass that trace
 * and hang.
 *
 * The prefixes are what makes it a test of that difference. A corpus of whole
 * documents says JSONPartial a few dozen times; its prefixes say it at every
 * place a document can be cut.
 */
#include <stdio.h>
#include <string.h>

#include "core_json.h"

/* Longer files get their whole status only. Two are longer, and both are the
 * same few bytes over and over. */
#define MAX_PREFIXED    1000U

static char filebuf[ 1 << 20 ];

static char letter( const char * buf,
                    size_t n )
{
    switch( JSON_Validate( buf, n ) )
    {
        case JSONSuccess: return 'V';
        case JSONIllegalDocument: return 'I';
        case JSONPartial: return 'P';
        case JSONMaxDepthExceeded: return 'D';
        case JSONBadParameter: return 'B';
        default: return '?';
    }
}

int main( int argc, char ** argv )
{
    char name[ 512 ];
    FILE * list = ( argc < 2 ) ? NULL : fopen( argv[ 1 ], "r" );

    if( list == NULL )
    {
        fprintf( stderr, "usage: status_driver <file list>\n" );
        return 2;
    }

    while( fgets( name, sizeof name, list ) != NULL )
    {
        char path[ 1024 ];
        size_t n, k;
        FILE * f;

        name[ strcspn( name, "\r\n" ) ] = '\0';
        ( void ) snprintf( path, sizeof path, "test_parsing/%s", name );
        f = fopen( path, "rb" );

        if( f == NULL )
        {
            fprintf( stderr, "cannot open %s\n", path );
            return 2;
        }

        n = fread( filebuf, 1, sizeof filebuf, f );
        fclose( f );

        /* <name> <the whole file> <every shorter prefix, from no bytes up> */
        printf( "%s %c ", name, letter( filebuf, n ) );

        if( ( n == 0U ) || ( n > MAX_PREFIXED ) )
        {
            putchar( '-' );
        }
        else
        {
            for( k = 0; k < n; k++ )
            {
                putchar( letter( filebuf, k ) );
            }
        }

        putchar( '\n' );
    }

    fclose( list );
    return 0;
}
